use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nexas_assets::{fnv1a_lower_hash, MovieLocator};

use crate::audio::AudioMixer;

pub const FULLSCREEN_MOVIE_ID: i32 = -999;

// -----------------------------------------------------------------------------
// FFI to crates/nexas-vm/c/nexas_video.c (FFmpeg 7.1 avformat/avcodec/swresample)
// -----------------------------------------------------------------------------

#[repr(C)]
struct NexasVideoDecoder {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
struct NexasVideoInfo {
    width: i32,
    height: i32,
    duration_sec: f64,
    fps: f64,
    has_audio: i32,
    audio_sample_rate: i32,
    audio_channels: i32,
}

type NexasReadFn = extern "C" fn(*mut c_void, *mut u8, i32) -> i32;
type NexasSeekFn = extern "C" fn(*mut c_void, i64, i32) -> i64;
type NexasAudioFn = extern "C" fn(*mut c_void, *const f32, i32);

extern "C" {
    fn nexas_video_open_callbacks(
        io_opaque: *mut c_void,
        read_fn: NexasReadFn,
        seek_fn: NexasSeekFn,
        out_info: *mut NexasVideoInfo,
    ) -> *mut NexasVideoDecoder;

    fn nexas_video_next_frame_ex(
        dec: *mut NexasVideoDecoder,
        out_y: *mut u8,
        out_u: *mut u8,
        out_v: *mut u8,
        out_pts_sec: *mut f64,
        out_flags: *mut i32,
        skip_yuv: i32,
        audio_opaque: *mut c_void,
        audio_cb: Option<NexasAudioFn>,
    ) -> i32;

    fn nexas_video_seek_start(dec: *mut NexasVideoDecoder) -> i32;
    fn nexas_video_close(dec: *mut NexasVideoDecoder);
}

// -----------------------------------------------------------------------------
// Custom AVIO reader supporting LooseFile, Uncompressed PacSlice, and In-Memory
// -----------------------------------------------------------------------------

enum VideoIoReader {
    File {
        file: File,
        len: u64,
        pos: u64,
    },
    PacSlice {
        file: File,
        base: u64,
        len: u64,
        pos: u64,
    },
    Memory {
        data: Vec<u8>,
        pos: usize,
    },
}

impl VideoIoReader {
    fn prepare(locator: &MovieLocator, cache_dir: &Path) -> Option<Self> {
        match locator {
            MovieLocator::LooseFile { path, .. } => {
                let file = File::open(path).ok()?;
                let len = file.metadata().ok()?.len();
                Some(Self::File { file, len, pos: 0 })
            }
            MovieLocator::PacSlice {
                pac_path,
                offset,
                len,
                ..
            } => {
                let mut file = File::open(pac_path).ok()?;
                file.seek(SeekFrom::Start(*offset)).ok()?;
                Some(Self::PacSlice {
                    file,
                    base: *offset,
                    len: *len,
                    pos: 0,
                })
            }
            MovieLocator::PacCompressed {
                resolved_name,
                archive,
                entry_idx,
            } => {
                let entry = &archive.entries[*entry_idx];
                // Small compressed movies (<= 16 MB) decode straight into RAM
                if entry.orig_size <= 16 * 1024 * 1024 {
                    let data = archive.read_entry(entry).ok()?;
                    return Some(Self::Memory { data, pos: 0 });
                }
                // Large compressed movies (e.g. 118 MB opening.wmv / 212 MB ed_mio.wmv)
                // stream-decompress into disk cache with <2 MB peak RAM and instant reuse.
                let _ = std::fs::create_dir_all(cache_dir);
                let h = fnv1a_lower_hash(resolved_name);
                let cache_path = cache_dir.join(format!("{h:016x}_{}.mov", entry.orig_size));
                let already_valid = std::fs::metadata(&cache_path)
                    .map(|m| m.len() == entry.orig_size as u64)
                    .unwrap_or(false);
                if !already_valid {
                    if let Err(e) = archive.stream_entry_to_file(entry, &cache_path) {
                        log::warn!("Movie stream decompress failed for {resolved_name}: {e}");
                        return None;
                    }
                }
                let file = File::open(&cache_path).ok()?;
                let len = file.metadata().ok()?.len();
                Some(Self::File { file, len, pos: 0 })
            }
        }
    }

    fn read_bytes(&mut self, dst: &mut [u8]) -> i32 {
        match self {
            Self::File { file, len, pos } => {
                let rem = len.saturating_sub(*pos);
                if rem == 0 {
                    return 0;
                }
                let to_read = (dst.len() as u64).min(rem) as usize;
                match file.read(&mut dst[..to_read]) {
                    Ok(n) => {
                        *pos += n as u64;
                        n as i32
                    }
                    Err(_) => 0,
                }
            }
            Self::PacSlice {
                file,
                base: _,
                len,
                pos,
            } => {
                let rem = len.saturating_sub(*pos);
                if rem == 0 {
                    return 0;
                }
                let to_read = (dst.len() as u64).min(rem) as usize;
                match file.read(&mut dst[..to_read]) {
                    Ok(n) => {
                        *pos += n as u64;
                        n as i32
                    }
                    Err(_) => 0,
                }
            }
            Self::Memory { data, pos } => {
                if *pos >= data.len() {
                    return 0;
                }
                let n = dst.len().min(data.len() - *pos);
                dst[..n].copy_from_slice(&data[*pos..*pos + n]);
                *pos += n;
                n as i32
            }
        }
    }

    fn seek_bytes(&mut self, offset: i64, whence: i32) -> i64 {
        const AVSEEK_SIZE: i32 = 0x10000;
        match self {
            Self::File { file, len, pos } => {
                if whence == AVSEEK_SIZE {
                    return *len as i64;
                }
                let target = match whence {
                    0 => offset,
                    1 => *pos as i64 + offset,
                    2 => *len as i64 + offset,
                    _ => return -1,
                };
                if target < 0 || target > *len as i64 {
                    return -1;
                }
                if file.seek(SeekFrom::Start(target as u64)).is_ok() {
                    *pos = target as u64;
                    target
                } else {
                    -1
                }
            }
            Self::PacSlice {
                file,
                base,
                len,
                pos,
            } => {
                if whence == AVSEEK_SIZE {
                    return *len as i64;
                }
                let target = match whence {
                    0 => offset,
                    1 => *pos as i64 + offset,
                    2 => *len as i64 + offset,
                    _ => return -1,
                };
                if target < 0 || target > *len as i64 {
                    return -1;
                }
                if file.seek(SeekFrom::Start(*base + target as u64)).is_ok() {
                    *pos = target as u64;
                    target
                } else {
                    -1
                }
            }
            Self::Memory { data, pos } => {
                if whence == AVSEEK_SIZE {
                    return data.len() as i64;
                }
                let target = match whence {
                    0 => offset,
                    1 => *pos as i64 + offset,
                    2 => data.len() as i64 + offset,
                    _ => return -1,
                };
                if target < 0 || target > data.len() as i64 {
                    return -1;
                }
                *pos = target as usize;
                target
            }
        }
    }
}

extern "C" fn rust_avio_read(opaque: *mut c_void, buf: *mut u8, buf_size: i32) -> i32 {
    if opaque.is_null() || buf.is_null() || buf_size <= 0 {
        return 0;
    }
    let reader = unsafe { &mut *(opaque as *mut VideoIoReader) };
    let slice = unsafe { std::slice::from_raw_parts_mut(buf, buf_size as usize) };
    reader.read_bytes(slice)
}

extern "C" fn rust_avio_seek(opaque: *mut c_void, offset: i64, whence: i32) -> i64 {
    if opaque.is_null() {
        return -1;
    }
    let reader = unsafe { &mut *(opaque as *mut VideoIoReader) };
    reader.seek_bytes(offset, whence)
}

struct AudioCbCtx {
    pending_pcm: Vec<f32>,
}

extern "C" fn rust_audio_cb(opaque: *mut c_void, samples: *const f32, frame_count: i32) {
    if opaque.is_null() || samples.is_null() || frame_count <= 0 {
        return;
    }
    let ctx = unsafe { &mut *(opaque as *mut AudioCbCtx) };
    let slice = unsafe { std::slice::from_raw_parts(samples, frame_count as usize * 2) };
    ctx.pending_pcm.extend_from_slice(slice);
}

// -----------------------------------------------------------------------------
// Decoded YUV420p Frame & Threaded VideoPlayer
// -----------------------------------------------------------------------------

#[derive(Clone)]
pub struct YuvFrame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    /// bit 0 = full-range (JPEG), bit 1 = BT.709 color matrix
    pub flags: i32,
    pub pts_sec: f64,
    pub seq: u64,
}

struct VideoShared {
    width: u32,
    height: u32,
    fps: f64,
    duration_sec: f64,
    looping: bool,
    paused: bool,
    global_paused: bool,
    volume_pct: i32,
    ready: bool,
    finished: bool,
    stop_requested: bool,
    clock_sec: f64,
    frame_seq: u64,
    latest_frame: Option<Arc<YuvFrame>>,
}

pub struct VideoPlayer {
    stream_id: i32,
    audio: Arc<Mutex<AudioMixer>>,
    shared: Arc<Mutex<VideoShared>>,
    thread: Option<JoinHandle<()>>,
}

impl VideoPlayer {
    pub fn start(
        stream_id: i32,
        locator: MovieLocator,
        cache_dir: PathBuf,
        audio: Arc<Mutex<AudioMixer>>,
        looping: bool,
        volume_pct: i32,
    ) -> Self {
        if let Ok(mut m) = audio.lock() {
            m.set_movie_volume(stream_id, volume_pct);
        }
        let shared = Arc::new(Mutex::new(VideoShared {
            width: 0,
            height: 0,
            fps: 30.0,
            duration_sec: 0.0,
            looping,
            paused: false,
            global_paused: false,
            volume_pct,
            ready: false,
            finished: false,
            stop_requested: false,
            clock_sec: 0.0,
            frame_seq: 0,
            latest_frame: None,
        }));

        let bg_shared = Arc::clone(&shared);
        let bg_audio = Arc::clone(&audio);
        let name = locator.resolved_name().to_owned();
        let thread = thread::Builder::new()
            .name(format!("nexas-video-{stream_id}"))
            .spawn(move || {
                Self::decode_thread_main(stream_id, locator, cache_dir, bg_audio, bg_shared);
            })
            .ok();
        if thread.is_none() {
            log::warn!("Failed to spawn video thread for {name}");
            if let Ok(mut s) = shared.lock() {
                s.finished = true;
            }
        }

        Self {
            stream_id,
            audio,
            shared,
            thread,
        }
    }

    fn decode_thread_main(
        stream_id: i32,
        locator: MovieLocator,
        cache_dir: PathBuf,
        audio: Arc<Mutex<AudioMixer>>,
        shared: Arc<Mutex<VideoShared>>,
    ) {
        let name = locator.resolved_name().to_owned();
        let Some(reader) = VideoIoReader::prepare(&locator, &cache_dir) else {
            log::warn!("Video prepare failed for {name}");
            if let Ok(mut s) = shared.lock() {
                s.finished = true;
            }
            return;
        };

        if shared.lock().map(|s| s.stop_requested).unwrap_or(true) {
            return;
        }

        let mut reader_box = Box::new(reader);
        let mut info = NexasVideoInfo::default();
        let dec = unsafe {
            nexas_video_open_callbacks(
                (&mut *reader_box as *mut VideoIoReader) as *mut c_void,
                rust_avio_read,
                rust_avio_seek,
                &mut info,
            )
        };
        if dec.is_null() || info.width <= 0 || info.height <= 0 {
            log::warn!("FFmpeg open failed for {name}");
            if let Ok(mut s) = shared.lock() {
                s.finished = true;
            }
            return;
        }

        let w = info.width as u32;
        let h = info.height as u32;
        let cw = w.div_ceil(2);
        let ch = h.div_ceil(2);
        log::info!(
            "Video opened: {name} ({w}x{h} @ {:.2}fps, dur={:.1}s, audio={})",
            info.fps,
            info.duration_sec,
            info.has_audio != 0
        );

        if let Ok(mut s) = shared.lock() {
            s.width = w;
            s.height = h;
            s.fps = info.fps;
            s.duration_sec = info.duration_sec;
        }

        let y_len = (w * h) as usize;
        let uv_len = (cw * ch) as usize;
        let has_audio = info.has_audio != 0;

        // 8-frame decode-ahead queue + recycled YUV buffer pool eliminates 90+ MB/sec heap churn on Android.
        const MAX_PREBUFFER_FRAMES: usize = 8;
        let mut decoded_queue: VecDeque<YuvFrame> = VecDeque::with_capacity(MAX_PREBUFFER_FRAMES + 1);
        let mut free_pool: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = Vec::with_capacity(MAX_PREBUFFER_FRAMES + 3);
        let mut audio_ctx = AudioCbCtx {
            pending_pcm: Vec::with_capacity(8192),
        };
        let mut eof_reached = false;
        let mut published_any = false;
        let mut consec_skips = 0u32;
        let mut last_decoded_pts_sec = 0.0f64;
        let mut last_eff_clock = 0.0f64;

        loop {
            let (stop, paused, vol_pct, wall_clock) = {
                let Ok(s) = shared.lock() else { break };
                (s.stop_requested, s.paused || s.global_paused, s.volume_pct, s.clock_sec)
            };
            if stop {
                break;
            }
            if paused {
                thread::sleep(Duration::from_millis(8));
                continue;
            }

            // Compute smooth monotonic playback clock (follows hardware audio played clock without oscillation)
            let raw_clock = if has_audio && vol_pct > 0 && published_any {
                let (played_s, buf_s) = audio
                    .lock()
                    .map(|m| (m.movie_played_sec(stream_id), m.movie_buffered_sec(stream_id)))
                    .unwrap_or((0.0, 0.0));
                if played_s > 0.02 && buf_s > 0.005 {
                    // Only jump to wall_clock on explicit headless fast-forward seek (> 0.75s ahead)
                    if wall_clock - played_s > 0.75 {
                        wall_clock
                    } else {
                        played_s
                    }
                } else {
                    wall_clock
                }
            } else {
                wall_clock
            };
            let eff_clock = raw_clock.max(last_eff_clock);
            last_eff_clock = eff_clock;

            // 1. Decode ahead while queue has room and EOF not yet hit
            let need_more_frames = !eof_reached && decoded_queue.len() < MAX_PREBUFFER_FRAMES;
            if need_more_frames {
                let behind_sec = eff_clock - last_decoded_pts_sec;
                let skip_yuv = published_any
                    && decoded_queue.is_empty()
                    && behind_sec > 0.085
                    && consec_skips < 3;

                let (mut f_y, mut f_u, mut f_v) = if skip_yuv {
                    (Vec::new(), Vec::new(), Vec::new())
                } else if let Some(bufs) = free_pool.pop() {
                    bufs
                } else {
                    (vec![0u8; y_len], vec![0u8; uv_len], vec![0u8; uv_len])
                };
                let mut pts_sec = 0.0f64;
                let mut flags = 0i32;
                audio_ctx.pending_pcm.clear();

                let ret = unsafe {
                    nexas_video_next_frame_ex(
                        dec,
                        f_y.as_mut_ptr(),
                        f_u.as_mut_ptr(),
                        f_v.as_mut_ptr(),
                        &mut pts_sec,
                        &mut flags,
                        if skip_yuv { 1 } else { 0 },
                        (&mut audio_ctx as *mut AudioCbCtx) as *mut c_void,
                        Some(rust_audio_cb),
                    )
                };

                // Flush batched audio PCM with a SINGLE brief lock per decoded frame.
                if !audio_ctx.pending_pcm.is_empty() && vol_pct > 0 {
                    if let Ok(mut m) = audio.lock() {
                        m.push_movie_pcm(stream_id, &audio_ctx.pending_pcm);
                    }
                }

                if ret == 1 {
                    last_decoded_pts_sec = pts_sec;
                    if skip_yuv {
                        consec_skips += 1;
                    } else {
                        consec_skips = 0;
                        decoded_queue.push_back(YuvFrame {
                            width: w,
                            height: h,
                            y: f_y,
                            u: f_u,
                            v: f_v,
                            flags,
                            pts_sec,
                            seq: 0,
                        });
                    }
                } else if ret == 0 {
                    if !skip_yuv && free_pool.len() < MAX_PREBUFFER_FRAMES + 3 {
                        free_pool.push((f_y, f_u, f_v));
                    }
                    eof_reached = true;
                } else {
                    log::warn!("Video decode error ({ret}) for {name}");
                    if let Ok(mut s) = shared.lock() {
                        s.finished = true;
                    }
                    break;
                }
            }

            // Wait for brief audio pre-buffer (up to 3 frames) on initial startup before publishing frame 0
            if !published_any && !eof_reached && has_audio && vol_pct > 0 && decoded_queue.len() < 3 {
                continue;
            }

            // 2. Publish due video frame(s) from the front of the queue (zero-copy Arc swap + buffer recycle.)
            let mut due_frame: Option<YuvFrame> = None;
            while let Some(front) = decoded_queue.front() {
                if !published_any || eff_clock + 0.006 >= front.pts_sec {
                    if let Some(prev) = due_frame.replace(decoded_queue.pop_front().unwrap()) {
                        if prev.y.len() == y_len && free_pool.len() < MAX_PREBUFFER_FRAMES + 3 {
                            free_pool.push((prev.y, prev.u, prev.v));
                        }
                    }
                    if !published_any {
                        break;
                    }
                } else {
                    break;
                }
            }
            if let Some(mut frame) = due_frame {
                let mut prev_arc: Option<Arc<YuvFrame>> = None;
                if let Ok(mut s) = shared.lock() {
                    if s.stop_requested {
                        break;
                    }
                    s.frame_seq += 1;
                    frame.seq = s.frame_seq;
                    s.ready = true;
                    prev_arc = s.latest_frame.replace(Arc::new(frame));
                }
                if let Some(old_arc) = prev_arc {
                    if let Ok(old) = Arc::try_unwrap(old_arc) {
                        if old.y.len() == y_len && free_pool.len() < MAX_PREBUFFER_FRAMES + 3 {
                            free_pool.push((old.y, old.u, old.v));
                        }
                    }
                }
                published_any = true;
            }

            // 3. Handle EOF once queued video frames (and buffered audio) finish
            if eof_reached && decoded_queue.is_empty() {
                let should_loop = shared.lock().map(|s| s.looping && !s.stop_requested).unwrap_or(false);
                if should_loop {
                    let sr = unsafe { nexas_video_seek_start(dec) };
                    if sr < 0 {
                        if let Ok(mut s) = shared.lock() {
                            s.finished = true;
                        }
                        break;
                    }
                    if let Ok(mut s) = shared.lock() {
                        s.clock_sec = 0.0;
                    }
                    if let Ok(mut m) = audio.lock() {
                        m.clear_movie_pcm(stream_id);
                    }
                    eof_reached = false;
                    published_any = false;
                    consec_skips = 0;
                    last_decoded_pts_sec = 0.0;
                    last_eff_clock = 0.0;
                    continue;
                } else {
                    let rem_audio = if has_audio && vol_pct > 0 {
                        audio.lock().map(|m| m.movie_buffered_sec(stream_id)).unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    if rem_audio > 0.04 {
                        thread::sleep(Duration::from_millis(8));
                        continue;
                    }
                    if let Ok(mut s) = shared.lock() {
                        s.finished = true;
                    }
                    break;
                }
            }

            // 4. Only sleep when the decode-ahead queue is already FULL (otherwise keep pre-buffering.)
            if decoded_queue.len() >= MAX_PREBUFFER_FRAMES || eof_reached {
                if let Some(next_f) = decoded_queue.front() {
                    let wait_ms = ((next_f.pts_sec - eff_clock) * 1000.0).clamp(1.0, 5.0) as u64;
                    thread::sleep(Duration::from_millis(wait_ms));
                } else {
                    thread::sleep(Duration::from_millis(4));
                }
            }
        }

        unsafe {
            nexas_video_close(dec);
        }
        drop(reader_box);
    }

    pub fn advance(&self, dt_ms: f32) {
        if let Ok(mut s) = self.shared.lock() {
            if s.ready && !s.paused && !s.global_paused && !s.finished {
                s.clock_sec += (dt_ms.max(0.0) as f64) / 1000.0;
            }
        }
    }

    pub fn set_looping(&self, looping: bool) {
        if let Ok(mut s) = self.shared.lock() {
            s.looping = looping;
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(mut s) = self.shared.lock() {
            s.paused = paused;
        }
        if paused {
            if let Ok(mut m) = self.audio.lock() {
                m.clear_movie_pcm(self.stream_id);
            }
        }
    }

    pub fn set_global_paused(&self, paused: bool) {
        if let Ok(mut s) = self.shared.lock() {
            s.global_paused = paused;
        }
        if paused {
            if let Ok(mut m) = self.audio.lock() {
                m.clear_movie_pcm(self.stream_id);
            }
        }
    }

    pub fn set_volume(&self, vol_pct: i32) {
        if let Ok(mut s) = self.shared.lock() {
            s.volume_pct = vol_pct.clamp(0, 100);
        }
        if let Ok(mut m) = self.audio.lock() {
            m.set_movie_volume(self.stream_id, vol_pct);
        }
    }

    pub fn is_ready(&self) -> bool {
        self.shared.lock().map(|s| s.ready).unwrap_or(false)
    }

    pub fn is_finished(&self) -> bool {
        self.shared.lock().map(|s| s.finished).unwrap_or(true)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.shared
            .lock()
            .map(|s| (s.width, s.height))
            .unwrap_or((0, 0))
    }

    pub fn latest_frame_if_newer(&self, last_seq: u64) -> Option<Arc<YuvFrame>> {
        let s = self.shared.lock().ok()?;
        if s.frame_seq == 0 || s.frame_seq == last_seq {
            return None;
        }
        s.latest_frame.clone()
    }

    /// Block briefly until frame 0 is decoded (or finished/timed out); used by headless verification.
    pub fn wait_until_ready(&self, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if let Ok(s) = self.shared.lock() {
                if s.ready || s.finished || s.stop_requested {
                    return s.ready;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.is_ready()
    }

    /// Advance the video clock to `target_sec` and wait until a frame at or past `target_sec` is decoded.
    pub fn seek_advance_for_verify(&self, target_sec: f64, timeout_ms: u64) {
        if !self.wait_until_ready(timeout_ms) {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        if let Ok(mut s) = self.shared.lock() {
            s.clock_sec = s.clock_sec.max(target_sec);
        }
        while Instant::now() < deadline {
            if let Ok(s) = self.shared.lock() {
                if s.finished || s.stop_requested {
                    break;
                }
                if let Some(f) = &s.latest_frame {
                    if f.pts_sec + 0.05 >= target_sec {
                        break;
                    }
                }
            }
            thread::sleep(Duration::from_millis(8));
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        if let Ok(mut s) = self.shared.lock() {
            s.stop_requested = true;
        }
        if let Ok(mut m) = self.audio.lock() {
            m.stop_movie_audio(self.stream_id);
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

pub struct VideoManager {
    players: HashMap<i32, VideoPlayer>,
    cache_dir: PathBuf,
}

impl VideoManager {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self {
            players: HashMap::new(),
            cache_dir,
        }
    }

    pub fn play_object(
        &mut self,
        obj_id: i32,
        locator: MovieLocator,
        audio: Arc<Mutex<AudioMixer>>,
        looping: bool,
        volume_pct: i32,
    ) {
        self.players.remove(&obj_id);
        let player = VideoPlayer::start(
            obj_id,
            locator,
            self.cache_dir.clone(),
            audio,
            looping,
            volume_pct,
        );
        self.players.insert(obj_id, player);
    }

    pub fn play_fullscreen(
        &mut self,
        locator: MovieLocator,
        audio: Arc<Mutex<AudioMixer>>,
        volume_pct: i32,
    ) {
        self.players.remove(&FULLSCREEN_MOVIE_ID);
        let player = VideoPlayer::start(
            FULLSCREEN_MOVIE_ID,
            locator,
            self.cache_dir.clone(),
            audio,
            false,
            volume_pct,
        );
        self.players.insert(FULLSCREEN_MOVIE_ID, player);
    }

    pub fn stop(&mut self, id: i32) {
        self.players.remove(&id);
    }

    pub fn stop_all_objects(&mut self) {
        self.players.retain(|&k, _| k == FULLSCREEN_MOVIE_ID);
    }

    pub fn stop_fullscreen(&mut self) {
        self.players.remove(&FULLSCREEN_MOVIE_ID);
    }

    pub fn stop_all(&mut self) {
        self.players.clear();
    }

    pub fn get(&self, id: i32) -> Option<&VideoPlayer> {
        self.players.get(&id)
    }

    pub fn active_ids(&self) -> Vec<i32> {
        self.players.keys().copied().collect()
    }

    pub fn set_volume(&self, id: i32, vol_pct: i32) {
        if let Some(p) = self.players.get(&id) {
            p.set_volume(vol_pct);
        }
    }

    pub fn set_looping(&self, id: i32, looping: bool) {
        if let Some(p) = self.players.get(&id) {
            p.set_looping(looping);
        }
    }

    pub fn set_paused(&self, id: i32, paused: bool) {
        if let Some(p) = self.players.get(&id) {
            p.set_paused(paused);
        }
    }

    pub fn set_global_paused(&self, paused: bool) {
        for p in self.players.values() {
            p.set_global_paused(paused);
        }
    }

    pub fn is_finished(&self, id: i32) -> bool {
        self.players.get(&id).is_none_or(|p| p.is_finished())
    }

    pub fn dimensions(&self, id: i32) -> (u32, u32) {
        self.players
            .get(&id)
            .map(|p| p.dimensions())
            .unwrap_or((0, 0))
    }

    pub fn tick(
        &self,
        dt_ms: f32,
        overlay_open: bool,
        bg_movie_ids: &HashSet<i32>,
        user_paused_ids: &HashSet<i32>,
    ) {
        for (&id, player) in &self.players {
            let should_pause = if id == FULLSCREEN_MOVIE_ID {
                overlay_open
            } else {
                user_paused_ids.contains(&id) || (overlay_open && !bg_movie_ids.contains(&id))
            };
            player.set_paused(should_pause);
            if !should_pause {
                player.advance(dt_ms);
            }
        }
    }
}
