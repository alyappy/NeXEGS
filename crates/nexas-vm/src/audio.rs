use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::sync::Arc;

use hound::{SampleFormat, WavReader};
use lewton::inside_ogg::OggStreamReader;

extern "C" {
    fn nexas_audio_decode_mem(
        data: *const u8,
        len: i32,
        out_pcm: *mut *mut f32,
        out_frames: *mut i32,
        out_sample_rate: *mut i32,
    ) -> i32;
    fn nexas_audio_free_pcm(pcm: *mut f32);
}

#[derive(Debug, Clone)]
pub struct DecodedAudio {
    /// Interleaved stereo f32 samples (-1.0..=1.0).
    pub samples: Arc<Vec<f32>>,
    pub sample_rate: u32,
    pub total_frames: usize,
}

impl DecodedAudio {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 12 {
            return None;
        }
        // Try native SIMD C FFmpeg decoder first (10-20x faster than pure-Rust lewton on Android ARM64.),
        // falling back cleanly to Rust decoders if needed.
        if let Some(fast) = Self::decode_ffmpeg(bytes) {
            return Some(fast);
        }
        if &bytes[0..4] == b"OggS" {
            Self::decode_ogg(bytes)
        } else if &bytes[0..4] == b"RIFF" {
            Self::decode_wav(bytes)
        } else {
            Self::decode_ogg(bytes).or_else(|| Self::decode_wav(bytes))
        }
    }

    fn decode_ffmpeg(bytes: &[u8]) -> Option<Self> {
        let len = i32::try_from(bytes.len()).ok()?;
        let mut pcm_ptr: *mut f32 = std::ptr::null_mut();
        let mut frames: i32 = 0;
        let mut rate: i32 = 0;
        let ok = unsafe {
            nexas_audio_decode_mem(
                bytes.as_ptr(),
                len,
                &mut pcm_ptr,
                &mut frames,
                &mut rate,
            )
        };
        if ok == 0 || pcm_ptr.is_null() || frames <= 0 || rate <= 0 {
            if !pcm_ptr.is_null() {
                unsafe { nexas_audio_free_pcm(pcm_ptr) };
            }
            return None;
        }
        let total_frames = frames as usize;
        let slice = unsafe { std::slice::from_raw_parts(pcm_ptr, total_frames * 2) };
        let stereo = slice.to_vec();
        unsafe { nexas_audio_free_pcm(pcm_ptr) };
        Some(Self {
            samples: Arc::new(stereo),
            sample_rate: rate as u32,
            total_frames,
        })
    }

    fn decode_ogg(bytes: &[u8]) -> Option<Self> {
        let mut reader = OggStreamReader::new(Cursor::new(bytes)).ok()?;
        let channels = reader.ident_hdr.audio_channels as usize;
        let sample_rate = reader.ident_hdr.audio_sample_rate;
        if channels == 0 || sample_rate == 0 {
            return None;
        }
        let mut stereo = Vec::new();
        while let Ok(Some(pck)) = reader.read_dec_packet_itl() {
            if channels == 1 {
                stereo.reserve(pck.len() * 2);
                for s in pck {
                    let f = s as f32 / 32768.0;
                    stereo.push(f);
                    stereo.push(f);
                }
            } else {
                let frames = pck.len() / channels;
                stereo.reserve(frames * 2);
                for i in 0..frames {
                    let l = pck[i * channels] as f32 / 32768.0;
                    let r = pck[i * channels + 1] as f32 / 32768.0;
                    stereo.push(l);
                    stereo.push(r);
                }
            }
        }
        let total_frames = stereo.len() / 2;
        if total_frames == 0 {
            return None;
        }
        Some(Self {
            samples: Arc::new(stereo),
            sample_rate,
            total_frames,
        })
    }

    fn decode_wav(bytes: &[u8]) -> Option<Self> {
        let reader = WavReader::new(Cursor::new(bytes)).ok()?;
        let spec = reader.spec();
        let channels = spec.channels as usize;
        if channels == 0 || spec.sample_rate == 0 {
            return None;
        }
        let raw: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
            (SampleFormat::Float, _) => reader
                .into_samples::<f32>()
                .filter_map(Result::ok)
                .collect(),
            (SampleFormat::Int, 8) => reader
                .into_samples::<i8>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / 128.0)
                .collect(),
            (SampleFormat::Int, 16) => reader
                .into_samples::<i16>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / 32768.0)
                .collect(),
            (SampleFormat::Int, 24) => reader
                .into_samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / 8_388_608.0)
                .collect(),
            (SampleFormat::Int, _) => reader
                .into_samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / 2_147_483_648.0)
                .collect(),
        };
        let frames = raw.len() / channels;
        if frames == 0 {
            return None;
        }
        let mut stereo = Vec::with_capacity(frames * 2);
        if channels == 1 {
            for s in raw {
                stereo.push(s);
                stereo.push(s);
            }
        } else {
            for i in 0..frames {
                stereo.push(raw[i * channels]);
                stereo.push(raw[i * channels + 1]);
            }
        }
        Some(Self {
            samples: Arc::new(stereo),
            sample_rate: spec.sample_rate,
            total_frames: frames,
        })
    }
}

#[derive(Debug, Clone)]
struct VoiceChannel {
    audio: DecodedAudio,
    pos_frames: f64,
    looping: bool,
    loop_start_frame: usize,
    vol: f32,
    vol_target: f32,
    vol_rate_per_sec: f32,
    stop_at_zero: bool,
    pan: f32,   // -1.0 .. 1.0
    speed: f32, // 1.0 = normal
    finished: bool,
}

impl VoiceChannel {
    fn new(audio: DecodedAudio, looping: bool, loop_start: usize, vol: f32) -> Self {
        let loop_start_frame = if loop_start < audio.total_frames {
            loop_start
        } else {
            0
        };
        Self {
            audio,
            pos_frames: 0.0,
            looping,
            loop_start_frame,
            vol,
            vol_target: vol,
            vol_rate_per_sec: 0.0,
            stop_at_zero: false,
            pan: 0.0,
            speed: 1.0,
            finished: false,
        }
    }

    fn set_fade(&mut self, target: f32, duration_sec: f32, stop_on_zero: bool) {
        self.vol_target = target.clamp(0.0, 2.0);
        self.stop_at_zero = stop_on_zero;
        if duration_sec <= 0.001 {
            self.vol = self.vol_target;
            self.vol_rate_per_sec = 0.0;
            if stop_on_zero && self.vol <= 0.001 {
                self.finished = true;
            }
        } else {
            self.vol_rate_per_sec = (self.vol_target - self.vol) / duration_sec;
        }
    }

    fn mix_into(&mut self, out: &mut [f32], out_rate: u32, bus_gain: f32) -> f32 {
        if self.finished || self.audio.total_frames == 0 {
            return 0.0;
        }
        let step = (self.audio.sample_rate as f64 / out_rate as f64) * self.speed.clamp(0.25, 4.0) as f64;
        let samples = &self.audio.samples;
        let total = self.audio.total_frames;
        let dt_per_frame = 1.0 / out_rate as f32;
        let pan_l = (1.0 - self.pan.max(0.0)).clamp(0.0, 1.0);
        let pan_r = (1.0 + self.pan.min(0.0)).clamp(0.0, 1.0);
        let mut energy = 0.0f32;
        let frames = out.len() / 2;

        for f in 0..frames {
            if self.vol_rate_per_sec != 0.0 {
                let next = self.vol + self.vol_rate_per_sec * dt_per_frame;
                if (self.vol_rate_per_sec > 0.0 && next >= self.vol_target)
                    || (self.vol_rate_per_sec < 0.0 && next <= self.vol_target)
                {
                    self.vol = self.vol_target;
                    self.vol_rate_per_sec = 0.0;
                    if self.stop_at_zero && self.vol <= 0.001 {
                        self.finished = true;
                        break;
                    }
                } else {
                    self.vol = next;
                }
            }

            let idx0 = self.pos_frames as usize;
            if idx0 >= total {
                if self.looping {
                    self.pos_frames = self.loop_start_frame as f64;
                } else {
                    self.finished = true;
                    break;
                }
            }
            let idx0 = (self.pos_frames as usize).min(total - 1);
            let idx1 = if idx0 + 1 < total {
                idx0 + 1
            } else if self.looping {
                self.loop_start_frame.min(total - 1)
            } else {
                idx0
            };
            let frac = (self.pos_frames - idx0 as f64) as f32;
            let l0 = samples[idx0 * 2];
            let r0 = samples[idx0 * 2 + 1];
            let l1 = samples[idx1 * 2];
            let r1 = samples[idx1 * 2 + 1];
            let sl = l0 + (l1 - l0) * frac;
            let sr = r0 + (r1 - r0) * frac;

            let g = self.vol * bus_gain;
            let ol = sl * g * pan_l;
            let or = sr * g * pan_r;
            out[f * 2] += ol;
            out[f * 2 + 1] += or;
            energy += ol * ol + or * or;

            self.pos_frames += step;
            if self.pos_frames >= total as f64 {
                if self.looping {
                    let loop_len = (total - self.loop_start_frame).max(1) as f64;
                    while self.pos_frames >= total as f64 {
                        self.pos_frames -= loop_len;
                    }
                } else {
                    self.finished = true;
                    break;
                }
            }
        }
        (energy / (frames.max(1) as f32 * 2.0)).sqrt()
    }
}

#[derive(Debug, Default)]
struct MovieAudioStream {
    /// Interleaved stereo f32 @ 48 kHz
    samples: VecDeque<f32>,
    vol: f32,
    pos_frac: f64,
    played_frames: u64,
    last_l: f32,
    last_r: f32,
    was_underrun: bool,
}

impl MovieAudioStream {
    const SRC_RATE: u32 = 48_000;
    const MAX_BUFFERED_FLOATS: usize = 48_000 * 2 * 4; // 4.0 sec stereo cap (never chops normal pre-buffer)

    fn buffered_sec(&self) -> f64 {
        (self.samples.len() / 2) as f64 / Self::SRC_RATE as f64
    }

    fn played_sec(&self) -> f64 {
        self.played_frames as f64 / Self::SRC_RATE as f64
    }

    fn push(&mut self, stereo_f32: &[f32]) {
        if self.vol <= 0.001 || stereo_f32.is_empty() {
            return;
        }
        let incoming = stereo_f32.len();
        if self.samples.len() + incoming > Self::MAX_BUFFERED_FLOATS {
            let excess = (self.samples.len() + incoming - Self::MAX_BUFFERED_FLOATS) & !1;
            let drain = excess.min(self.samples.len());
            self.samples.drain(..drain);
        }
        self.samples.extend(stereo_f32.iter().copied());
    }

    fn mix_into(&mut self, out: &mut [f32], out_rate: u32, bus_gain: f32) {
        if self.vol <= 0.001 || out_rate == 0 {
            return;
        }
        let g = self.vol * bus_gain;
        let frames = out.len() / 2;
        if self.samples.len() < 2 {
            // Smooth micro-decay on underrun (no hard click/pop to 0.0.)
            if self.last_l.abs() > 1e-5 || self.last_r.abs() > 1e-5 {
                let ramp = frames.min(32);
                for f in 0..ramp {
                    let k = 1.0 - (f as f32 / ramp as f32);
                    out[f * 2] += self.last_l * k * g;
                    out[f * 2 + 1] += self.last_r * k * g;
                }
                self.last_l = 0.0;
                self.last_r = 0.0;
            }
            self.was_underrun = true;
            return;
        }

        let fade_in_frames = if self.was_underrun { 32usize } else { 0usize };
        self.was_underrun = false;
        let mut consumed_src_frames = 0u64;

        if out_rate == Self::SRC_RATE {
            for f in 0..frames {
                let (Some(l), Some(r)) = (self.samples.pop_front(), self.samples.pop_front())
                else {
                    // Smooth tail fade on mid-buffer underrun
                    let rem = (frames - f).min(32);
                    for k_i in 0..rem {
                        let k = 1.0 - (k_i as f32 / rem as f32);
                        out[(f + k_i) * 2] += self.last_l * k * g;
                        out[(f + k_i) * 2 + 1] += self.last_r * k * g;
                    }
                    self.last_l = 0.0;
                    self.last_r = 0.0;
                    self.was_underrun = true;
                    break;
                };
                let ramp = if fade_in_frames > 0 && f < fade_in_frames {
                    (f + 1) as f32 / fade_in_frames as f32
                } else {
                    1.0
                };
                out[f * 2] += l * g * ramp;
                out[f * 2 + 1] += r * g * ramp;
                self.last_l = l;
                self.last_r = r;
                consumed_src_frames += 1;
            }
        } else {
            let step = Self::SRC_RATE as f64 / out_rate as f64;
            for f in 0..frames {
                let avail_frames = self.samples.len() / 2;
                if avail_frames == 0 {
                    self.was_underrun = true;
                    break;
                }
                let l0 = self.samples[0];
                let r0 = self.samples[1];
                let (l1, r1) = if avail_frames >= 2 {
                    (self.samples[2], self.samples[3])
                } else {
                    (l0, r0)
                };
                let frac = self.pos_frac as f32;
                let ramp = if fade_in_frames > 0 && f < fade_in_frames {
                    (f + 1) as f32 / fade_in_frames as f32
                } else {
                    1.0
                };
                let sl = l0 + (l1 - l0) * frac;
                let sr = r0 + (r1 - r0) * frac;
                out[f * 2] += sl * g * ramp;
                out[f * 2 + 1] += sr * g * ramp;
                self.last_l = sl;
                self.last_r = sr;
                self.pos_frac += step;
                let adv = self.pos_frac.floor() as usize;
                if adv > 0 {
                    self.pos_frac -= adv as f64;
                    let drop_floats = (adv * 2).min(self.samples.len());
                    self.samples.drain(..drop_floats);
                    consumed_src_frames += (drop_floats / 2) as u64;
                }
            }
        }
        self.played_frames += consumed_src_frames;
    }
}

pub struct AudioMixer {
    pub master_vol: f32,
    pub bgm_vol: f32,
    pub se_vol: f32,
    pub voice_vol: f32,
    pub sys_se_vol: f32,
    pub sys_voice_vol: f32,
    pub paused: bool,
    pub muted: bool,

    bgm: Option<VoiceChannel>,
    bgm_no: i32,
    bgm_paused: bool,
    voice: Option<VoiceChannel>,
    extra_voices: Vec<VoiceChannel>,
    voice_rms: f32,
    sys_voice: Option<VoiceChannel>,
    se_channels: HashMap<i32, VoiceChannel>,
    oneshot_se: Vec<VoiceChannel>,
    sys_se: Vec<VoiceChannel>,
    loop_voices: HashMap<i32, VoiceChannel>,
    movie_streams: HashMap<i32, MovieAudioStream>,
    cache: HashMap<String, (DecodedAudio, u64)>,
    cache_tick: u64,
    cache_bytes: usize,
}

impl Default for AudioMixer {
    fn default() -> Self {
        Self {
            master_vol: 1.0,
            bgm_vol: 0.8,
            se_vol: 0.85,
            voice_vol: 1.0,
            sys_se_vol: 0.8,
            sys_voice_vol: 0.9,
            paused: false,
            muted: false,
            bgm: None,
            bgm_no: -1,
            bgm_paused: false,
            voice: None,
            extra_voices: Vec::new(),
            voice_rms: 0.0,
            sys_voice: None,
            se_channels: HashMap::new(),
            oneshot_se: Vec::new(),
            sys_se: Vec::new(),
            loop_voices: HashMap::new(),
            movie_streams: HashMap::new(),
            cache: HashMap::new(),
            cache_tick: 0,
            cache_bytes: 0,
        }
    }
}

impl AudioMixer {
    pub fn get_cached(&mut self, key: &str) -> Option<DecodedAudio> {
        self.cache_tick = self.cache_tick.wrapping_add(1);
        let tick = self.cache_tick;
        if let Some((audio, last)) = self.cache.get_mut(key) {
            *last = tick;
            return Some(audio.clone());
        }
        None
    }

    pub fn insert_cached(&mut self, key: String, decoded: DecodedAudio) {
        const MAX_CACHE_BYTES: usize = 96 * 1024 * 1024;
        const MAX_CACHE_ENTRIES: usize = 128;

        let entry_bytes = decoded.samples.len() * std::mem::size_of::<f32>();
        if let Some((old, _)) = self.cache.remove(&key) {
            self.cache_bytes = self
                .cache_bytes
                .saturating_sub(old.samples.len() * std::mem::size_of::<f32>());
        }
        if self.cache_bytes + entry_bytes > MAX_CACHE_BYTES || self.cache.len() >= MAX_CACHE_ENTRIES {
            let mut order: Vec<(String, u64)> = self
                .cache
                .iter()
                .map(|(k, (_, t))| (k.clone(), *t))
                .collect();
            order.sort_by_key(|(_, t)| *t);
            let target_bytes = (MAX_CACHE_BYTES * 3) / 4;
            let target_entries = (MAX_CACHE_ENTRIES * 3) / 4;
            for (evict_k, _) in order {
                if self.cache_bytes + entry_bytes <= target_bytes && self.cache.len() < target_entries {
                    break;
                }
                if let Some((old, _)) = self.cache.remove(&evict_k) {
                    self.cache_bytes = self
                        .cache_bytes
                        .saturating_sub(old.samples.len() * std::mem::size_of::<f32>());
                }
            }
        }
        self.cache_tick = self.cache_tick.wrapping_add(1);
        self.cache_bytes += entry_bytes;
        self.cache.insert(key, (decoded, self.cache_tick));
    }

    pub fn decode_cached(&mut self, key: &str, bytes: &[u8]) -> Option<DecodedAudio> {
        if let Some(a) = self.get_cached(key) {
            return Some(a);
        }
        let decoded = DecodedAudio::decode(bytes)?;
        self.insert_cached(key.to_owned(), decoded.clone());
        Some(decoded)
    }

    pub fn play_bgm(
        &mut self,
        bgm_no: i32,
        audio: DecodedAudio,
        vol_pct: i32,
        loop_sample: usize,
        fade_in_ms: i32,
        start_vol_pct: i32,
    ) {
        let target = (vol_pct as f32 / 100.0).clamp(0.0, 1.5);
        // If the exact same BGM is already playing (and not fading out to stop), smoothly adjust volume instead of restarting.
        if self.bgm_no == bgm_no {
            if let Some(ch) = &mut self.bgm {
                if !ch.finished && !ch.stop_at_zero {
                    ch.set_fade(target, fade_in_ms as f32 / 1000.0, false);
                    return;
                }
            }
        }
        let init_v = if fade_in_ms > 0 {
            (start_vol_pct as f32 / 100.0).clamp(0.0, 1.5)
        } else {
            target
        };
        let mut ch = VoiceChannel::new(audio, true, loop_sample, init_v);
        if fade_in_ms > 0 {
            ch.set_fade(target, fade_in_ms as f32 / 1000.0, false);
        }
        self.bgm = Some(ch);
        self.bgm_no = bgm_no;
        self.bgm_paused = false;
    }

    pub fn fade_bgm(&mut self, target_pct: i32, duration_ms: i32, stop_on_zero: bool) {
        if let Some(ch) = &mut self.bgm {
            ch.set_fade(
                (target_pct as f32 / 100.0).clamp(0.0, 1.5),
                duration_ms as f32 / 1000.0,
                stop_on_zero,
            );
        }
    }

    pub fn stop_bgm(&mut self) {
        self.bgm = None;
        self.bgm_no = -1;
        self.bgm_paused = false;
    }

    pub fn toggle_bgm_pause(&mut self) -> bool {
        if self.bgm.is_some() {
            self.bgm_paused = !self.bgm_paused;
        }
        self.bgm_paused
    }

    pub fn is_bgm_paused(&self) -> bool {
        self.bgm_paused
    }

    pub fn bgm_time_secs(&self) -> (u32, u32) {
        if let Some(ch) = &self.bgm {
            if !ch.finished && ch.audio.sample_rate > 0 {
                let cur = (ch.pos_frames / ch.audio.sample_rate as f64).floor().max(0.0) as u32;
                let tot = (ch.audio.total_frames as f64 / ch.audio.sample_rate as f64).floor().max(0.0) as u32;
                return (cur.min(tot), tot);
            }
        }
        (0, 0)
    }

    pub fn current_bgm_no(&self) -> i32 {
        if self.bgm.as_ref().is_some_and(|c| !c.finished) {
            self.bgm_no
        } else {
            -1
        }
    }

    pub fn is_bgm_fading(&self) -> bool {
        self.bgm
            .as_ref()
            .is_some_and(|c| !c.finished && c.vol_rate_per_sec != 0.0)
    }

    pub fn play_voice(&mut self, audio: DecodedAudio, vol_pct: i32) {
        self.play_voice_ex(audio, vol_pct, false);
    }

    pub fn play_voice_ex(&mut self, audio: DecodedAudio, vol_pct: i32, simultaneous: bool) {
        let ch = VoiceChannel::new(audio, false, 0, (vol_pct as f32 / 100.0).clamp(0.0, 1.5));
        if simultaneous {
            if self.extra_voices.len() >= 8 {
                self.extra_voices.remove(0);
            }
            self.extra_voices.push(ch);
        } else {
            self.voice = Some(ch);
            self.extra_voices.clear();
        }
    }

    pub fn stop_voice(&mut self) {
        self.voice = None;
        self.extra_voices.clear();
        self.voice_rms = 0.0;
    }

    pub fn is_voice_playing(&self) -> bool {
        self.voice.as_ref().is_some_and(|c| !c.finished)
            || self.extra_voices.iter().any(|c| !c.finished)
    }

    pub fn voice_level(&self) -> f32 {
        self.voice_rms
    }

    pub fn play_system_voice(&mut self, audio: DecodedAudio) {
        self.sys_voice = Some(VoiceChannel::new(audio, false, 0, 1.0));
    }

    pub fn stop_system_voice(&mut self) {
        self.sys_voice = None;
    }

    pub fn play_se_oneshot(&mut self, audio: DecodedAudio, vol_pct: i32, pan: i32, speed_pct: i32) {
        let mut ch = VoiceChannel::new(audio, false, 0, (vol_pct as f32 / 100.0).clamp(0.0, 1.5));
        ch.pan = (pan as f32 / 100.0).clamp(-1.0, 1.0);
        ch.speed = (speed_pct as f32 / 100.0).clamp(0.25, 4.0);
        if self.oneshot_se.len() >= 16 {
            self.oneshot_se.remove(0);
        }
        self.oneshot_se.push(ch);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn play_se_channel(
        &mut self,
        id: i32,
        audio: DecodedAudio,
        looping: bool,
        loop_start_frame: usize,
        vol_pct: i32,
        fade_ms: i32,
        start_pct: i32,
        pan: i32,
        speed_pct: i32,
    ) {
        let target = (vol_pct as f32 / 100.0).clamp(0.0, 1.5);
        let init_v = if fade_ms > 0 {
            (start_pct as f32 / 100.0).clamp(0.0, 1.5)
        } else {
            target
        };
        let mut ch = VoiceChannel::new(audio, looping, loop_start_frame, init_v);
        ch.pan = (pan as f32 / 100.0).clamp(-1.0, 1.0);
        ch.speed = (speed_pct as f32 / 100.0).clamp(0.25, 4.0);
        if fade_ms > 0 {
            ch.set_fade(target, fade_ms as f32 / 1000.0, false);
        }
        self.se_channels.insert(id, ch);
    }

    /// protdef.h:5186: SEFadeOut(-1) fades all ID-based SEs; SEFadeOut(-2) fades ALL SEs (incl. oneshots).
    pub fn fade_se(&mut self, id: i32, target_pct: i32, duration_ms: i32, stop_on_zero: bool) {
        let t = (target_pct as f32 / 100.0).clamp(0.0, 1.5);
        let sec = duration_ms as f32 / 1000.0;
        if id == -1 {
            for ch in self.se_channels.values_mut() {
                ch.set_fade(t, sec, stop_on_zero);
            }
        } else if id <= -2 {
            for ch in self.se_channels.values_mut() {
                ch.set_fade(t, sec, stop_on_zero);
            }
            for ch in &mut self.oneshot_se {
                ch.set_fade(t, sec, stop_on_zero);
            }
        } else if let Some(ch) = self.se_channels.get_mut(&id) {
            ch.set_fade(t, sec, stop_on_zero);
        }
    }

    /// protdef.h:5228: SEStop(-1) stops all oneshot SEs; SEStop(-2) stops ALL SEs (incl. SELoopPlay/SEFadePlay).
    pub fn stop_se(&mut self, id: i32) {
        if id == -1 {
            self.oneshot_se.clear();
        } else if id <= -2 {
            self.se_channels.clear();
            self.oneshot_se.clear();
        } else {
            self.se_channels.remove(&id);
        }
    }

    /// protdef.h:5240: IsExistSE/WaitSE(-1) checks ONLY oneshot SEs (`SEPlay`);
    /// id <= -2 checks ALL SEs (including `SELoopPlay`/`SEFadePlay` channels); id >= 0 checks channel `id`.
    pub fn is_se_playing(&self, id: i32) -> bool {
        if id == -1 {
            self.oneshot_se.iter().any(|c| !c.finished)
        } else if id <= -2 {
            self.se_channels.values().any(|c| !c.finished)
                || self.oneshot_se.iter().any(|c| !c.finished)
        } else {
            self.se_channels.get(&id).is_some_and(|c| !c.finished)
        }
    }

    pub fn play_system_se(&mut self, audio: DecodedAudio) {
        if self.sys_se.len() >= 8 {
            self.sys_se.remove(0);
        }
        self.sys_se.push(VoiceChannel::new(audio, false, 0, 1.0));
    }

    pub fn stop_system_se(&mut self) {
        self.sys_se.clear();
    }

    pub fn play_loop_voice(&mut self, id: i32, audio: DecodedAudio, vol_pct: i32, fade_ms: i32) {
        let target = (vol_pct as f32 / 100.0).clamp(0.0, 1.5);
        let mut ch = VoiceChannel::new(audio, true, 0, if fade_ms > 0 { 0.0 } else { target });
        if fade_ms > 0 {
            ch.set_fade(target, fade_ms as f32 / 1000.0, false);
        }
        self.loop_voices.insert(id, ch);
    }

    pub fn stop_loop_voice(&mut self, id: i32) {
        if id < 0 {
            self.loop_voices.clear();
        } else {
            self.loop_voices.remove(&id);
        }
    }

    pub fn set_movie_volume(&mut self, id: i32, vol_pct: i32) {
        let v = (vol_pct as f32 / 100.0).clamp(0.0, 1.5);
        let st = self.movie_streams.entry(id).or_default();
        st.vol = v;
        if v <= 0.001 {
            st.samples.clear();
        }
    }

    pub fn push_movie_pcm(&mut self, id: i32, stereo_f32: &[f32]) {
        if let Some(st) = self.movie_streams.get_mut(&id) {
            st.push(stereo_f32);
        }
    }

    pub fn clear_movie_pcm(&mut self, id: i32) {
        if let Some(st) = self.movie_streams.get_mut(&id) {
            st.samples.clear();
            st.pos_frac = 0.0;
            st.played_frames = 0;
            st.last_l = 0.0;
            st.last_r = 0.0;
            st.was_underrun = false;
        }
    }

    pub fn movie_buffered_sec(&self, id: i32) -> f64 {
        self.movie_streams
            .get(&id)
            .map(MovieAudioStream::buffered_sec)
            .unwrap_or(0.0)
    }

    pub fn movie_played_sec(&self, id: i32) -> f64 {
        self.movie_streams
            .get(&id)
            .map(MovieAudioStream::played_sec)
            .unwrap_or(0.0)
    }

    pub fn stop_movie_audio(&mut self, id: i32) {
        if id < 0 && id != -999 {
            self.movie_streams.clear();
        } else {
            self.movie_streams.remove(&id);
        }
    }

    pub fn stop_all(&mut self) {
        self.bgm = None;
        self.bgm_no = -1;
        self.bgm_paused = false;
        self.voice = None;
        self.extra_voices.clear();
        self.voice_rms = 0.0;
        self.sys_voice = None;
        self.se_channels.clear();
        self.oneshot_se.clear();
        self.loop_voices.clear();
        self.movie_streams.clear();
    }

    /// Mix all active channels into interleaved stereo `f32` buffer `out`.
    pub fn mix_interleaved_f32(&mut self, out: &mut [f32], out_sample_rate: u32) {
        out.fill(0.0);
        if self.paused || out_sample_rate == 0 {
            self.voice_rms = 0.0;
            return;
        }
        // Keep channels & movie A/V sync clocks advancing even when muted or master_vol == 0
        // so WaitSE(-1) (e.g. movie sync timers) and video clocks never freeze.
        let m = if self.muted { 0.0 } else { self.master_vol };
        if !self.bgm_paused {
            if let Some(ch) = &mut self.bgm {
                ch.mix_into(out, out_sample_rate, m * self.bgm_vol);
                if ch.finished {
                    self.bgm = None;
                    self.bgm_no = -1;
                }
            }
        }
        if let Some(ch) = &mut self.voice {
            self.voice_rms = ch.mix_into(out, out_sample_rate, m * self.voice_vol);
            if ch.finished {
                self.voice = None;
                self.voice_rms = 0.0;
            }
        } else {
            self.voice_rms = 0.0;
        }
        for ch in &mut self.extra_voices {
            let rms = ch.mix_into(out, out_sample_rate, m * self.voice_vol);
            self.voice_rms = self.voice_rms.max(rms);
        }
        self.extra_voices.retain(|c| !c.finished);
        if let Some(ch) = &mut self.sys_voice {
            ch.mix_into(out, out_sample_rate, m * self.sys_voice_vol);
            if ch.finished {
                self.sys_voice = None;
            }
        }
        for ch in self.se_channels.values_mut() {
            ch.mix_into(out, out_sample_rate, m * self.se_vol);
        }
        self.se_channels.retain(|_, c| !c.finished);
        for ch in &mut self.oneshot_se {
            ch.mix_into(out, out_sample_rate, m * self.se_vol);
        }
        self.oneshot_se.retain(|c| !c.finished);
        for ch in &mut self.sys_se {
            ch.mix_into(out, out_sample_rate, m * self.sys_se_vol);
        }
        self.sys_se.retain(|c| !c.finished);
        for ch in self.loop_voices.values_mut() {
            ch.mix_into(out, out_sample_rate, m * self.voice_vol);
        }
        self.loop_voices.retain(|_, c| !c.finished);
        for st in self.movie_streams.values_mut() {
            st.mix_into(out, out_sample_rate, m * self.bgm_vol);
        }

        // Soft limiter to prevent digital clipping
        for s in out.iter_mut() {
            *s = s.clamp(-0.98, 0.98);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_audio(frames: usize) -> DecodedAudio {
        DecodedAudio {
            samples: Arc::new(vec![0.5; frames * 2]),
            sample_rate: 48_000,
            total_frames: frames,
        }
    }

    #[test]
    fn se_channel_no_loop_stops_after_playback() {
        let mut mixer = AudioMixer::default();
        mixer.play_se_channel(0, dummy_audio(480), false, 0, 100, 0, 100, 0, 100);
        assert!(mixer.is_se_playing(0));
        let mut buf = vec![0.0f32; 1024 * 2];
        mixer.mix_interleaved_f32(&mut buf, 48_000);
        assert!(!mixer.is_se_playing(0), "non-looping SE channel must finish cleanly");
    }

    #[test]
    fn se_stop_minus1_vs_minus2_matches_protdef() {
        let mut mixer = AudioMixer::default();
        mixer.play_se_oneshot(dummy_audio(48_000), 100, 0, 100);
        mixer.play_se_channel(5, dummy_audio(48_000), true, 0, 100, 0, 100, 0, 100);
        // is_se_playing(-1) checks oneshots only; is_se_playing(-2) checks channels + oneshots
        assert!(mixer.is_se_playing(-1));
        assert!(mixer.is_se_playing(-2));
        assert!(mixer.is_se_playing(5));
        // SEStop(-1) stops oneshots only, preserving looping channel 5
        mixer.stop_se(-1);
        assert!(mixer.is_se_playing(5));
        assert!(!mixer.is_se_playing(-1), "WaitSE(-1) must NOT block on looping SE channels");
        assert!(mixer.is_se_playing(-2), "WaitSE(-2) must still report looping SE channel");
        assert!(mixer.oneshot_se.is_empty());
        // SEStop(-2) stops ALL SEs including channel 5
        mixer.stop_se(-2);
        assert!(!mixer.is_se_playing(5));
        assert!(!mixer.is_se_playing(-2));
    }

    #[test]
    fn voice_simultaneous_preserves_primary() {
        let mut mixer = AudioMixer::default();
        mixer.play_voice_ex(dummy_audio(48_000), 100, false);
        mixer.play_voice_ex(dummy_audio(48_000), 100, true);
        assert!(mixer.voice.is_some());
        assert_eq!(mixer.extra_voices.len(), 1);
        mixer.stop_voice();
        assert!(!mixer.is_voice_playing());
    }
}
