//! Native Windows PC NeXAS / Entergram binary save & config format reader/writer.
//!
//! Directly reads and writes standard Windows PC NeXAS files inside `<GameDir>/Save/`:
//! - `Config.dat` (version u32 + title\0 + zlib chunks `[config, sys_flags, bgm_flags, cg_flags, ...]`)
//! - `PlayerName.dat` (version u32=100 + 3 NUL-terminated strings: last, first, nickname)
//! - `Save001.dat`..`Save120.dat` (slots `0..120`)
//! - `AutoSave001.dat`..`AutoSave024.dat` (slots `120..144`)
//! - `QuickSave001.dat`..`QuickSave024.dat` (slots `144..168`)
//!
//! Each file writes standard Windows PC NeXAS binary chunks first so Windows runtimes can read it directly,
//! Windows `NeXAS.exe`), plus an optional trailing `NXEG` extension footer at EOF (ignored by
//! Windows `NeXAS.exe`) so NeXEGS can also roundtrip extended runtime state losslessly.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use nexas_assets::{
    clean_inline_with_names, decode_bytes, encode_bytes, GameDatabase, NexasVfs, TextEncoding,
};
use nexas_script::NexasScript;

use crate::save::{PersistentGlobalData, SaveSlotData, SaveSlotMeta};
use crate::scene::{
    pk, ObjectKind, PlaneState, SceneObject, SceneSnapshot, ScreenEffects, StandState, Tween,
    FADE_ALPHA, FILTER_NORMAL,
};

const NXEG_MAGIC: &[u8; 4] = b"NXEG";

/// Raw PC-only segments preserved from an existing `Config.dat` so saving from NeXEGS
/// never clobbers Windows-specific config structs or extra per-game unlock chunks.
#[derive(Debug, Clone, Default)]
pub struct RawPcConfigPreserve {
    pub version: u32,
    pub chunk0_raw: Vec<u8>,
    pub extra_chunks: Vec<Vec<u8>>,
    pub pc_tail: Vec<u8>,
    pub title_utf8: Option<bool>,
}

#[derive(Debug, Default)]
struct KvNode {
    ints: HashMap<String, i32>,
    strs: HashMap<String, String>,
    blobs: HashMap<String, Vec<u8>>,
    children: Vec<(String, KvNode)>,
}

impl KvNode {
    fn get_int(&self, key: &str, default: i32) -> i32 {
        self.ints.get(key).copied().unwrap_or(default)
    }

    fn get_str(&self, key: &str) -> String {
        self.strs.get(key).cloned().unwrap_or_default()
    }

    fn child(&self, key: &str) -> Option<&KvNode> {
        self.children.iter().find(|(k, _)| k == key).map(|(_, n)| n)
    }

    fn insert_int(&mut self, key: &str, val: i32) {
        self.ints.insert(key.to_owned(), val);
    }

    fn insert_str(&mut self, key: &str, val: impl Into<String>) {
        self.strs.insert(key.to_owned(), val.into());
    }

    fn insert_blob(&mut self, key: &str, val: Vec<u8>) {
        self.blobs.insert(key.to_owned(), val);
    }

    fn push_child(&mut self, key: impl Into<String>, node: KvNode) {
        self.children.push((key.into(), node));
    }
}

/// Map internal NeXEGS slot index directly to native Windows PC NeXAS filename:
/// - `0..120`   -> `Save001.dat`..`Save120.dat`
/// - `120..144` -> `AutoSave001.dat`..`AutoSave024.dat`
/// - `144..168` -> `QuickSave001.dat`..`QuickSave024.dat`
pub fn slot_filename(slot: usize) -> String {
    if slot < 120 {
        format!("Save{:03}.dat", slot + 1)
    } else if slot < 144 {
        format!("AutoSave{:03}.dat", slot - 119)
    } else if slot < 168 {
        format!("QuickSave{:03}.dat", slot - 143)
    } else {
        format!("Save{:03}.dat", slot + 1)
    }
}

/// Strip optional trailing `NXEG` footer (`b"NXEG" + zlib_json + u32_le(clen) + b"NXEG"`).
/// Returns `(pure_pc_prefix, optional_decompressed_json_bytes)`.
pub fn strip_nxeg_footer(data: &[u8]) -> (&[u8], Option<Vec<u8>>) {
    let len = data.len();
    if len < 12 || &data[len - 4..] != NXEG_MAGIC {
        return (data, None);
    }
    let clen = u32::from_le_bytes(data[len - 8..len - 4].try_into().unwrap()) as usize;
    if len < 12 + clen {
        return (data, None);
    }
    let start = len - 12 - clen;
    if &data[start..start + 4] != NXEG_MAGIC {
        return (data, None);
    }
    let compressed = &data[start + 4..len - 8];
    let mut dec = ZlibDecoder::new(compressed);
    let mut out = Vec::new();
    if dec.read_to_end(&mut out).is_ok() {
        (&data[..start], Some(out))
    } else {
        (data, None)
    }
}

fn append_nxeg_footer(out: &mut Vec<u8>, payload: &[u8]) {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    if enc.write_all(payload).is_err() {
        return;
    }
    let Ok(comp) = enc.finish() else { return };
    out.extend_from_slice(NXEG_MAGIC);
    out.extend_from_slice(&comp);
    out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
    out.extend_from_slice(NXEG_MAGIC);
}

fn append_zlib_chunk(out: &mut Vec<u8>, raw: &[u8]) {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    let _ = enc.write_all(raw);
    let comp = enc.finish().unwrap_or_default();
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
    out.extend_from_slice(&comp);
}

fn decompress_zlib_chunks_limited(data: &[u8], max_chunks: usize) -> (Vec<Vec<u8>>, usize) {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while out.len() < max_chunks && pos + 10 <= data.len() {
        let _ulen = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let clen = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if clen >= 2
            && pos + 8 + clen <= data.len()
            && data[pos + 8] == 0x78
            && matches!(data[pos + 9], 0x01 | 0x5E | 0x9C | 0xDA)
        {
            let mut dec = ZlibDecoder::new(&data[pos + 8..pos + 8 + clen]);
            let mut buf = Vec::new();
            if dec.read_to_end(&mut buf).is_ok() {
                out.push(buf);
                pos += 8 + clen;
                continue;
            }
        }
        break;
    }
    (out, pos)
}

fn decompress_zlib_chunks(data: &[u8]) -> (Vec<Vec<u8>>, usize) {
    decompress_zlib_chunks_limited(data, 64)
}

fn read_cstr(b: &[u8], pos: &mut usize, enc: TextEncoding) -> Option<String> {
    let nul = b.get(*pos..)?.iter().position(|&x| x == 0)?;
    let raw = &b[*pos..*pos + nul];
    *pos += nul + 1;
    // Modern Entergram titles use UTF-8; legacy titles use Shift-JIS
    if let Ok(utf8) = std::str::from_utf8(raw) {
        Some(utf8.to_owned())
    } else {
        Some(decode_bytes(raw, enc, false))
    }
}

fn write_cstr(out: &mut Vec<u8>, s: &str, use_utf8: bool) {
    out.extend_from_slice(&encode_bytes(s, use_utf8));
    out.push(0);
}

fn read_i32_le(b: &[u8], pos: &mut usize) -> Option<i32> {
    if *pos + 4 > b.len() {
        return None;
    }
    let v = i32::from_le_bytes(b[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    Some(v)
}

fn parse_kv_node(b: &[u8], pos: &mut usize, enc: TextEncoding, depth: usize) -> Option<KvNode> {
    if depth > 12 {
        return None;
    }
    let _hdr0 = read_i32_le(b, pos)?;
    let int_cnt = read_i32_le(b, pos)?;
    if !(0..=20_000).contains(&int_cnt) {
        return None;
    }
    let mut ints = HashMap::with_capacity(int_cnt as usize);
    for _ in 0..int_cnt {
        let k = read_cstr(b, pos, enc)?;
        let v = read_i32_le(b, pos)?;
        ints.insert(k, v);
    }
    let str_cnt = read_i32_le(b, pos)?;
    if !(0..=20_000).contains(&str_cnt) {
        return None;
    }
    let mut strs = HashMap::with_capacity(str_cnt as usize);
    for _ in 0..str_cnt {
        let k = read_cstr(b, pos, enc)?;
        let v = read_cstr(b, pos, enc)?;
        strs.insert(k, v);
    }
    let blob_cnt = read_i32_le(b, pos)?;
    if !(0..=10_000).contains(&blob_cnt) {
        return None;
    }
    let mut blobs = HashMap::with_capacity(blob_cnt as usize);
    for _ in 0..blob_cnt {
        let k = read_cstr(b, pos, enc)?;
        let len = read_i32_le(b, pos)?;
        if len < 0 || *pos + (len as usize) > b.len() {
            return None;
        }
        let d = b[*pos..*pos + (len as usize)].to_vec();
        *pos += len as usize;
        blobs.insert(k, d);
    }
    let child_cnt = read_i32_le(b, pos)?;
    if !(0..=10_000).contains(&child_cnt) {
        return None;
    }
    let mut children = Vec::with_capacity(child_cnt as usize);
    for _ in 0..child_cnt {
        let k = read_cstr(b, pos, enc)?;
        let ch = parse_kv_node(b, pos, enc, depth + 1)?;
        children.push((k, ch));
    }
    Some(KvNode {
        ints,
        strs,
        blobs,
        children,
    })
}

fn encode_kv_node(node: &KvNode, use_utf8: bool) -> Vec<u8> {
    let mut out = Vec::new();
    encode_kv_node_into(node, use_utf8, &mut out);
    out
}

fn encode_kv_node_into(node: &KvNode, use_utf8: bool, out: &mut Vec<u8>) {
    out.extend_from_slice(&0i32.to_le_bytes());

    let mut ints: Vec<(&String, &i32)> = node.ints.iter().collect();
    ints.sort_by(|a, b| a.0.cmp(b.0));
    out.extend_from_slice(&(ints.len() as i32).to_le_bytes());
    for (k, &v) in ints {
        write_cstr(out, k, use_utf8);
        out.extend_from_slice(&v.to_le_bytes());
    }

    let mut strs: Vec<(&String, &String)> = node.strs.iter().collect();
    strs.sort_by(|a, b| a.0.cmp(b.0));
    out.extend_from_slice(&(strs.len() as i32).to_le_bytes());
    for (k, v) in strs {
        write_cstr(out, k, use_utf8);
        write_cstr(out, v, use_utf8);
    }

    let mut blobs: Vec<(&String, &Vec<u8>)> = node.blobs.iter().collect();
    blobs.sort_by(|a, b| a.0.cmp(b.0));
    out.extend_from_slice(&(blobs.len() as i32).to_le_bytes());
    for (k, d) in blobs {
        write_cstr(out, k, use_utf8);
        out.extend_from_slice(&(d.len() as i32).to_le_bytes());
        out.extend_from_slice(d);
    }

    out.extend_from_slice(&(node.children.len() as i32).to_le_bytes());
    for (k, ch) in &node.children {
        write_cstr(out, k, use_utf8);
        encode_kv_node_into(ch, use_utf8, out);
    }
}

/// Resolve a save filename inside `save_dir` case-insensitively (critical on Android Linux ext4
/// when users copy `config.dat`, `save001.dat`, `playername.dat`, etc. from Windows).
pub fn resolve_file_ci(save_dir: &Path, filename: &str) -> std::path::PathBuf {
    let direct = save_dir.join(filename);
    if direct.exists() {
        return direct;
    }
    if let Ok(rd) = fs::read_dir(save_dir) {
        for entry in rd.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.eq_ignore_ascii_case(filename) {
                    return entry.path();
                }
            }
        }
    }
    direct
}

fn prefer_utf8_pc_save(vfs: Option<&NexasVfs>, db: Option<&GameDatabase>) -> bool {
    if vfs.map(|v| v.uses_u8_format).unwrap_or(false) {
        return true;
    }
    if let Some(d) = db {
        // Legacy Shift-JIS games (e.g. Ai Kiss, Aonatsu) use Shift-JIS even when split UI SPMs exist.
        return d.detected_encoding == TextEncoding::Utf8;
    }
    true
}

fn is_legacy_256_zoom_game(vfs: Option<&NexasVfs>, db: Option<&GameDatabase>) -> bool {
    if vfs.map(|v| v.uses_u8_format).unwrap_or(false) {
        return false;
    }
    if let Some(d) = db {
        return d.detected_encoding == TextEncoding::ShiftJis;
    }
    false
}

fn default_thumb_dims(db: Option<&GameDatabase>) -> (u32, u32) {
    if let Some(d) = db {
        let w = d.ui.save_thumb_w;
        let h = d.ui.save_thumb_h;
        if w >= 64 && h >= 48 {
            return (w.min(512) as u32, h.min(320) as u32);
        }
    }
    (192, 108)
}

fn infer_thumb_dims(raw_len: usize, hdr_w: u32, hdr_h: u32, def_w: u32, def_h: u32) -> Option<(u32, u32)> {
    if hdr_w > 0 && hdr_h > 0 {
        if let Some(exp) = (hdr_w as usize).checked_mul(hdr_h as usize)?.checked_mul(4) {
            if raw_len >= exp {
                return Some((hdr_w, hdr_h));
            }
        }
    }
    if def_w > 0 && def_h > 0 {
        if let Some(exp) = (def_w as usize).checked_mul(def_h as usize)?.checked_mul(4) {
            if raw_len == exp {
                return Some((def_w, def_h));
            }
        }
    }
    // Standard NeXAS save menu thumbnail dimensions across legacy & modern titles
    const CANDIDATES: &[(u32, u32)] = &[
        (192, 108),
        (262, 140),
        (288, 162),
        (320, 180),
        (256, 144),
        (240, 135),
        (160, 90),
        (200, 112),
        (160, 120),
        (200, 150),
        (192, 144),
    ];
    for &(cw, ch) in CANDIDATES {
        if (cw as usize) * (ch as usize) * 4 == raw_len {
            return Some((cw, ch));
        }
    }
    if def_w > 0 && def_h > 0 {
        if let Some(exp) = (def_w as usize).checked_mul(def_h as usize)?.checked_mul(4) {
            if raw_len >= exp {
                return Some((def_w, def_h));
            }
        }
    }
    None
}

fn decode_pc_thumbnail_rgba(raw: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if w == 0 || h == 0 || raw.len() < expected {
        return None;
    }
    // Windows NeXAS stores thumbnails as top-down D3DFMT_X8R8G8B8 / BGRA (`[B, G, R, A]`)
    let mut rgba = vec![0u8; expected];
    for i in (0..expected).step_by(4) {
        rgba[i] = raw[i + 2];     // R
        rgba[i + 1] = raw[i + 1]; // G
        rgba[i + 2] = raw[i];     // B
        rgba[i + 3] = 255;        // opaque
    }
    Some(rgba)
}

fn encode_pc_thumbnail_bgra(rgba: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let expected = (dst_w as usize) * (dst_h as usize) * 4;
    let Some(img) = image::RgbaImage::from_raw(src_w, src_h, rgba.to_vec()) else {
        return vec![0u8; expected];
    };
    let resized = if src_w == dst_w && src_h == dst_h {
        img
    } else {
        image::imageops::resize(&img, dst_w, dst_h, image::imageops::FilterType::Triangle)
    };
    let raw = resized.as_raw();
    let mut bgra = vec![0u8; expected];
    for i in (0..expected.min(raw.len())).step_by(4) {
        bgra[i] = raw[i + 2];     // B
        bgra[i + 1] = raw[i + 1]; // G
        bgra[i + 2] = raw[i];     // R
        bgra[i + 3] = 255;        // X/A
    }
    bgra
}

fn parse_timestamp_str(s: &str) -> (i32, i32, i32, i32, i32, i32) {
    let mut nums = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse::<i32>().ok());
    let y = nums.next().unwrap_or(2025);
    let mo = nums.next().unwrap_or(1);
    let d = nums.next().unwrap_or(1);
    let h = nums.next().unwrap_or(0);
    let mi = nums.next().unwrap_or(0);
    let sc = nums.next().unwrap_or(0);
    (y, mo, d, h, mi, sc)
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("dat.tmp");
    if fs::write(&tmp, bytes).is_ok() {
        if fs::rename(&tmp, path).is_ok() {
            return true;
        }
        let _ = fs::remove_file(&tmp);
    }
    fs::write(path, bytes).is_ok()
}

// =============================================================================
// Native Config.dat + PlayerName.dat Read / Write
// =============================================================================

pub fn read_native_config(
    save_dir: &Path,
    vfs: Option<&NexasVfs>,
    _db: Option<&GameDatabase>,
) -> (PersistentGlobalData, RawPcConfigPreserve) {
    let enc = vfs.map(|v| v.encoding()).unwrap_or(TextEncoding::Auto);
    let mut data = PersistentGlobalData::default();
    let mut preserve = RawPcConfigPreserve {
        version: 120,
        ..Default::default()
    };

    let cfg_path = resolve_file_ci(save_dir, "Config.dat");
    if let Ok(bytes) = fs::read(&cfg_path) {
        let (pc_bytes, nxeg_json) = strip_nxeg_footer(&bytes);
        if let Some(ref jb) = nxeg_json {
            if let Ok(parsed) = serde_json::from_slice::<PersistentGlobalData>(jb) {
                data = parsed;
            }
        }
        if pc_bytes.len() > 12 {
            preserve.version = u32::from_le_bytes(pc_bytes[0..4].try_into().unwrap());
            if let Some(nul) = pc_bytes[4..].iter().position(|&b| b == 0) {
                let title_raw = &pc_bytes[4..4 + nul];
                if title_raw.iter().any(|&b| b >= 0x80) {
                    preserve.title_utf8 = Some(std::str::from_utf8(title_raw).is_ok());
                }
                let zpos = 4 + nul + 1;
                let (chunks, used) = decompress_zlib_chunks(&pc_bytes[zpos..]);
                if let Some(c0) = chunks.first() {
                    preserve.chunk0_raw = c0.clone();
                    // Sync Touch (10) & Mouse (8) FUNC_* bitmask bindings directly from PC Config.dat chunk 0
                    // when no NXEG user overrides exist yet (works across all chunk0 struct sizes.).
                    if nxeg_json.is_none() && c0.len() >= 1000 {
                        let is_func = |v: u32| {
                            v == 0 || v == 0x1000_0001 || (v.is_power_of_two() && v <= (1u32 << 27))
                        };
                        let rd = |off: usize| -> u32 {
                            u32::from_le_bytes(c0[off..off + 4].try_into().unwrap())
                        };
                        // Locate the 10 Touch Panel masks in PC Config.dat chunk0:
                        // Immediately preceded by `touch_enable` (0 or 1 at `off - 4`) and the 8 Mouse masks
                        // (`off - 36 .. off - 4`), and immediately followed by Gamepad masks (or optional bool + Gamepad).
                        // Touch[0..10] has >= 7 non-trivial FUNC_* bitmasks (>= 4) including high-bit click masks
                        // (`>= 0x10_0000`, e.g. PressAndTap=RIGHTCLICK / MultiTap=WHEELCLICK), while the preceding
                        // Mouse[4..8] (`off - 20 .. off - 4`) also has >= 3 non-trivial FUNC_* bitmasks (>= 4).
                        let scan_lo = c0.len().saturating_sub(1400).max(40);
                        let scan_hi = c0.len().saturating_sub(80);
                        for off in (scan_lo..scan_hi).step_by(4).rev() {
                            if rd(off - 4) > 1 {
                                continue;
                            }
                            let t_ok = (0..10).all(|k| is_func(rd(off + k * 4)));
                            if !t_ok {
                                continue;
                            }
                            let t_high = (0..10).filter(|&k| rd(off + k * 4) >= 4).count();
                            let t_click = (0..10).filter(|&k| rd(off + k * 4) >= 0x10_0000).count();
                            let m_off = off - 36;
                            let m_ok = (0..8).all(|k| is_func(rd(m_off + k * 4)))
                                && (4..8).filter(|&k| rd(m_off + k * 4) >= 4).count() >= 3;
                            if t_high >= 7 && t_click >= 1 && m_ok {
                                data.config.touch_cmds = (0..10)
                                    .map(|k| {
                                        nexas_assets::NativeUiConfig::func_bitmask_to_cmd_anim(
                                            rd(off + k * 4) as i32,
                                        )
                                    })
                                    .collect();
                                if rd(m_off) != 0 {
                                    data.config.mouse_cmds = (0..8)
                                        .map(|k| {
                                            nexas_assets::NativeUiConfig::func_bitmask_to_cmd_anim(
                                                rd(m_off + k * 4) as i32,
                                            )
                                        })
                                        .collect();
                                }
                                break;
                            }
                        }
                    }
                }
                if chunks.len() > 4 {
                    preserve.extra_chunks = chunks[4..].to_vec();
                }
                preserve.pc_tail = pc_bytes[zpos + used..].to_vec();

                // PC chunks 1..=3 hold the shared system, BGM, and CG flags.
                if let Some(c1) = chunks.get(1) {
                    data.system_flags.clear();
                    for (idx, chunk) in c1.chunks_exact(4).enumerate() {
                        let val = i32::from_le_bytes(chunk.try_into().unwrap());
                        if val != 0 {
                            data.system_flags.insert(idx as i32, val);
                        }
                    }
                }
                if let Some(c2) = chunks.get(2) {
                    data.bgm_flags.clear();
                    for (idx, chunk) in c2.chunks_exact(4).enumerate() {
                        let val = i32::from_le_bytes(chunk.try_into().unwrap());
                        if val != 0 {
                            data.bgm_flags.insert(idx as i32, val);
                        }
                    }
                }
                if let Some(c3) = chunks.get(3) {
                    data.cg_flags.clear();
                    for (idx, chunk) in c3.chunks_exact(4).enumerate() {
                        let val = i32::from_le_bytes(chunk.try_into().unwrap());
                        if val != 0 {
                            data.cg_flags.insert(idx as i32, val);
                        }
                    }
                }
            }
        }
    }

    // PlayerName.dat (ver: u32=100 + 3 NUL-terminated strings: last, first, nickname)
    let pn_path = resolve_file_ci(save_dir, "PlayerName.dat");
    if let Ok(bytes) = fs::read(&pn_path) {
        if bytes.len() > 4 {
            let mut pos = 4usize;
            for i in 0..3 {
                if let Some(s) = read_cstr(&bytes, &mut pos, enc) {
                    if !s.is_empty() {
                        data.player_names[i] = s;
                        data.player_name_changed[i] = true;
                    }
                }
            }
        }
    }

    (data, preserve)
}

pub fn write_native_config(
    save_dir: &Path,
    data: &PersistentGlobalData,
    preserve: &RawPcConfigPreserve,
    vfs: Option<&NexasVfs>,
    db: Option<&GameDatabase>,
) {
    let _ = fs::create_dir_all(save_dir);
    let use_utf8 = preserve
        .title_utf8
        .unwrap_or_else(|| prefer_utf8_pc_save(vfs, db));

    let ver = if preserve.version != 0 {
        preserve.version
    } else {
        120u32
    };
    let title = db
        .map(|d| d.game_title.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("NeXAS");

    let mut out = Vec::with_capacity(8192);
    out.extend_from_slice(&ver.to_le_bytes());
    write_cstr(&mut out, title, use_utf8);

    // Chunk 0: PC config struct (preserve verbatim if read from PC)
    let chunk0 = if !preserve.chunk0_raw.is_empty() {
        preserve.chunk0_raw.clone()
    } else {
        vec![0u8; if use_utf8 { 5692 } else { 5676 }]
    };
    append_zlib_chunk(&mut out, &chunk0);

    // Chunk 1: system_flags (minimum 1000 i32s = 4000 bytes)
    let sys_len = data
        .system_flags
        .keys()
        .filter(|&&k| k >= 0)
        .map(|&k| k as usize + 1)
        .max()
        .unwrap_or(0)
        .max(1000);
    let mut c1 = vec![0u8; sys_len * 4];
    for (&k, &v) in &data.system_flags {
        if k >= 0 && (k as usize) < sys_len {
            let off = (k as usize) * 4;
            c1[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    append_zlib_chunk(&mut out, &c1);

    // Chunk 2: bgm_flags
    let bgm_len = data
        .bgm_flags
        .keys()
        .filter(|&&k| k >= 0)
        .map(|&k| k as usize + 1)
        .max()
        .unwrap_or(0)
        .max(db.map(|d| d.bgms.len()).unwrap_or(0))
        .max(64);
    let mut c2 = vec![0u8; bgm_len * 4];
    for (&k, &v) in &data.bgm_flags {
        if k >= 0 && (k as usize) < bgm_len {
            let off = (k as usize) * 4;
            c2[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    append_zlib_chunk(&mut out, &c2);

    // Chunk 3: visual / CG flags
    let cg_len = data
        .cg_flags
        .keys()
        .filter(|&&k| k >= 0)
        .map(|&k| k as usize + 1)
        .max()
        .unwrap_or(0)
        .max(db.map(|d| d.visuals.len()).unwrap_or(0))
        .max(64);
    let mut c3 = vec![0u8; cg_len * 4];
    for (&k, &v) in &data.cg_flags {
        if k >= 0 && (k as usize) < cg_len {
            let off = (k as usize) * 4;
            c3[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    append_zlib_chunk(&mut out, &c3);

    // Chunks 4..: preserved verbatim from PC Config.dat (e.g. Ai Kiss replay/event/voice chunks)
    for extra in &preserve.extra_chunks {
        append_zlib_chunk(&mut out, extra);
    }

    // PC tail (or 4-byte zero read_msg_script_count when created fresh)
    if !preserve.pc_tail.is_empty() {
        out.extend_from_slice(&preserve.pc_tail);
    } else {
        out.extend_from_slice(&0u32.to_le_bytes());
    }

    // Optional NXEG footer for extended runtime settings (ignored by Windows NeXAS.exe)
    if let Ok(json) = serde_json::to_vec(data) {
        append_nxeg_footer(&mut out, &json);
    }

    let _ = write_file_atomic(&resolve_file_ci(save_dir, "Config.dat"), &out);

    // PlayerName.dat (whenever any player name is set or file already exists)
    let pn_path = resolve_file_ci(save_dir, "PlayerName.dat");
    if data.player_names.iter().any(|s| !s.is_empty()) || pn_path.exists() {
        let mut pn = Vec::with_capacity(64);
        pn.extend_from_slice(&100u32.to_le_bytes());
        for i in 0..3 {
            write_cstr(&mut pn, &data.player_names[i], use_utf8);
        }
        let _ = write_file_atomic(&pn_path, &pn);
    }
}

// =============================================================================
// Native Save###.dat / AutoSave###.dat / QuickSave###.dat Read / Write
// =============================================================================

/// Find instruction index (PC) right after the statement matching `script_label` (`OP(29, label)`)
/// or fallback `script_line` (`OP(44, line)`), so resuming after clicking advances cleanly.
fn resolve_script_pc(
    script_cache: &mut HashMap<String, Option<NexasScript>>,
    vfs: Option<&NexasVfs>,
    script_name: &str,
    bank_no: i32,
    script_label: i32,
    script_line: i32,
) -> usize {
    let Some(vfs) = vfs else { return 0 };
    if script_name.is_empty() {
        return 0;
    }
    let key = script_name.to_ascii_lowercase();
    let entry = script_cache.entry(key).or_insert_with(|| {
        let nb = vfs.read_script(script_name)?;
        NexasScript::parse(script_name, &nb.data, vfs.encoding()).ok()
    });
    let Some(sc) = entry.as_ref() else {
        return 0;
    };
    let n_ins = sc.main.instruction_count();
    let bank_start = sc.main.bank_entry_pc(bank_no).unwrap_or(0);

    if script_label > 0 {
        for pc in bank_start..n_ins {
            if sc.main.code[pc * 2] == 29 && sc.main.code[pc * 2 + 1] == script_label {
                for next_pc in (pc + 1)..(pc + 48).min(n_ins) {
                    if sc.main.code[next_pc * 2] == 29 && sc.main.code[next_pc * 2 + 1] != script_label {
                        return next_pc;
                    }
                }
                return pc;
            }
        }
    }

    if script_line > 0 {
        for pc in bank_start..n_ins {
            if sc.main.code[pc * 2] == 44 && sc.main.code[pc * 2 + 1] == script_line {
                for next_pc in (pc + 1)..(pc + 48).min(n_ins) {
                    if sc.main.code[next_pc * 2] == 44 && sc.main.code[next_pc * 2 + 1] != script_line {
                        return next_pc;
                    }
                }
                return pc;
            }
        }
    }
    bank_start
}

/// Fast header-only metadata extraction for Save/Load menu slot cards (reads only `chunk[0]`
/// + optional `NXEG` footer; does NOT decompress thumbnail or VM state).
pub fn read_native_slot_meta(path: &Path, slot: usize, enc: TextEncoding) -> Option<SaveSlotMeta> {
    let bytes = fs::read(path).ok()?;
    let (pc_bytes, nxeg_json) = strip_nxeg_footer(&bytes);

    if let Some(jb) = nxeg_json {
        if let Ok(d) = serde_json::from_slice::<SaveSlotData>(&jb) {
            let p_name = format!("{} {}", d.player_names[0], d.player_names[1])
                .trim()
                .to_owned();
            return Some(SaveSlotMeta {
                slot,
                timestamp_str: d.timestamp_str,
                speaker: d.speaker,
                message_excerpt: d.message_excerpt,
                custom_comment: d.custom_comment,
                event_name: String::new(),
                player_name: p_name,
                protected: d.protected,
                has_thumb: true,
            });
        }
    }

    let (chunks, _) = decompress_zlib_chunks_limited(pc_bytes, 1);
    let c0 = chunks.first()?;
    let mut pos0 = 0usize;
    let hdr = parse_kv_node(c0, &mut pos0, enc, 0)?;

    let year = hdr.get_int("セーブ年", 2025);
    let mon = hdr.get_int("セーブ月", 1);
    let day = hdr.get_int("セーブ日", 1);
    let hour = hdr.get_int("セーブ時", 0);
    let min = hdr.get_int("セーブ分", 0);
    let sec = hdr.get_int("セーブ秒", 0);
    let timestamp_str = format!("{year:04}/{mon:02}/{day:02} {hour:02}:{min:02}:{sec:02}");

    let p_last = hdr.get_str("プレイヤー：名字");
    let p_first = hdr.get_str("プレイヤー：名前");
    let player_name = if !p_last.is_empty() && !p_first.is_empty() {
        format!("{p_last} {p_first}")
    } else if !p_last.is_empty() {
        p_last.clone()
    } else {
        p_first.clone()
    };
    let names = [p_last, p_first, String::new()];
    let changed = [!names[0].is_empty(), !names[1].is_empty(), false];
    let raw_msg = hdr.get_str("メッセージ");
    let message_excerpt = clean_inline_with_names(&raw_msg, &names, &changed)
        .replace('\n', " ")
        .trim()
        .to_owned();
    let custom_comment = hdr.get_str("セーブタグ");
    let event_name = {
        let e1 = hdr.get_str("イベント名");
        if !e1.is_empty() { e1 } else { hdr.get_str("イベントタイトル") }
    };
    let protected = hdr.get_int("保護", 0) != 0 || hdr.get_int("マーキング", 0) != 0;

    Some(SaveSlotMeta {
        slot,
        timestamp_str,
        speaker: String::new(),
        message_excerpt,
        custom_comment,
        event_name,
        player_name,
        protected,
        has_thumb: true,
    })
}

/// Extract embedded BGRA thumbnail directly from `Save*.dat` `chunk[1]` as RGBA bytes.
pub fn read_native_slot_thumb_rgba(
    path: &Path,
    enc: TextEncoding,
    def_w: u32,
    def_h: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    let bytes = fs::read(path).ok()?;
    let (pc_bytes, _) = strip_nxeg_footer(&bytes);
    let (chunks, _) = decompress_zlib_chunks_limited(pc_bytes, 2);
    if chunks.len() < 2 {
        return None;
    }
    let mut pos0 = 0usize;
    let hdr = parse_kv_node(&chunks[0], &mut pos0, enc, 0)?;
    let hdr_w = hdr.get_int("セーブメニューサムネイル幅", 0).max(0) as u32;
    let hdr_h = hdr.get_int("セーブメニューサムネイル高さ", 0).max(0) as u32;
    let (tw, th) = infer_thumb_dims(chunks[1].len(), hdr_w, hdr_h, def_w, def_h)?;
    let rgba = decode_pc_thumbnail_rgba(&chunks[1], tw, th)?;
    Some((rgba, tw, th))
}

/// Parse ONLY the standard Windows PC binary chunks (`chunk[0]`..`chunk[3]`), ignoring any
/// `NXEG` footer. Used both for loading pure Windows PC saves and for verifying roundtrip
/// compatibility of NeXEGS-written saves with real Windows `NeXAS.exe`.
pub fn parse_pc_slot_chunks_only(
    pc_bytes: &[u8],
    target_slot: usize,
    vfs: Option<&NexasVfs>,
    db: Option<&GameDatabase>,
    script_cache: &mut HashMap<String, Option<NexasScript>>,
) -> Option<SaveSlotData> {
    let (chunks, _) = decompress_zlib_chunks_limited(pc_bytes, 4);
    if chunks.len() < 4 {
        return None;
    }
    let enc = vfs.map(|v| v.encoding()).unwrap_or(TextEncoding::Auto);

    let mut pos0 = 0usize;
    let hdr = parse_kv_node(&chunks[0], &mut pos0, enc, 0)?;

    let mut pos3 = 0usize;
    let state = parse_kv_node(&chunks[3], &mut pos3, enc, 0)?;

    let year = hdr.get_int("セーブ年", 2025);
    let mon = hdr.get_int("セーブ月", 1);
    let day = hdr.get_int("セーブ日", 1);
    let hour = hdr.get_int("セーブ時", 0);
    let min = hdr.get_int("セーブ分", 0);
    let sec = hdr.get_int("セーブ秒", 0);
    let timestamp_str = format!("{year:04}/{mon:02}/{day:02} {hour:02}:{min:02}:{sec:02}");

    let script_name = state.get_str("スクリプトファイル名");
    let bank_no = state.get_int("バンク番号", 0);
    let script_label = state.get_int("スクリプトラベル", 0);
    let script_line = state.get_int("スクリプト行数", 0);
    let pc = resolve_script_pc(script_cache, vfs, &script_name, bank_no, script_label, script_line);

    let bgm_no = state.get_int("BGM番号", -1);
    let event_no = state.get_int("イベント番号", -1);
    let char_no = state.get_int("キャラクター番号", -1);
    let stand_no = state.get_int("表情番号", -1);
    let win_type = state.get_int("ウィンドウタイプ", 0);
    let win_pat = state.get_int("ウィンドウパターン", 0);
    let speaker = state.get_str("名前");
    let raw_msg = {
        let s = state.get_str("メッセージ");
        if s.is_empty() { hdr.get_str("メッセージ") } else { s }
    };
    let custom_comment = {
        let s = hdr.get_str("セーブタグ");
        if s.is_empty() { state.get_str("セーブタグ") } else { s }
    };

    let p_last = state.get_str("プレイヤー：名字");
    let p_first = state.get_str("プレイヤー：名前");
    let p_nick = state.get_str("プレイヤー：ニックネーム");
    let player_names = [
        if !p_last.is_empty() { p_last } else { hdr.get_str("プレイヤー：名字") },
        if !p_first.is_empty() { p_first } else { hdr.get_str("プレイヤー：名前") },
        p_nick,
    ];
    let player_name_changed = [
        !player_names[0].is_empty(),
        !player_names[1].is_empty(),
        !player_names[2].is_empty(),
    ];

    // Legacy GIGA titles (e.g. Ai Kiss, Aonatsu) store zooms in fixed-point 256 (= 100%),
    // whereas modern Entergram titles (e.g. Seifuku, Nekura) store percent 100 (= 100%).
    let root_zx = state.get_int("X軸拡大率", 100);
    let legacy_256_zoom = root_zx >= 200
        || (is_legacy_256_zoom_game(vfs, db) && root_zx == 256);
    let zoom_default = if legacy_256_zoom { 256 } else { 100 };
    let to_zoom_pct = |v: i32| -> f32 {
        if legacy_256_zoom {
            (v as f32) * (100.0 / 256.0)
        } else {
            v as f32
        }
    };

    let screen_w = db.map(|d| d.screen_width).unwrap_or(1280);
    let screen_h = db.map(|d| d.screen_height).unwrap_or(720);

    // Flags
    let mut flags = HashMap::new();
    if let Some(fnode) = state.child("フラグ") {
        for (k, &v) in &fnode.ints {
            if let Ok(fid) = k.parse::<i32>() {
                flags.insert(fid, v);
            }
        }
    }

    // Local & global variables
    let decode_i32_vec = |blob: Option<&Vec<u8>>| -> Vec<i32> {
        blob.map(|b| {
            b.chunks_exact(4)
                .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
                .collect()
        })
        .unwrap_or_default()
    };
    let local_ints = decode_i32_vec(state.blobs.get("数値変数"));
    let global_ints = decode_i32_vec(state.blobs.get("グローバル数値変数"));

    let mut local_strs = Vec::new();
    if let Some(snode) = state.child("文字列変数") {
        let mut max_idx = 0usize;
        for k in snode.strs.keys() {
            if let Ok(idx) = k.parse::<usize>() {
                max_idx = max_idx.max(idx + 1);
            }
        }
        local_strs.resize(max_idx, String::new());
        for (k, v) in &snode.strs {
            if let Ok(idx) = k.parse::<usize>() {
                local_strs[idx] = v.clone();
            }
        }
    }

    // Planes + Visual CG + per-plane Scroll
    let mut planes = BTreeMap::new();
    if let Some(p_all) = state.child("プレーン") {
        for (pkey, p_node) in &p_all.children {
            let Ok(pid) = pkey.parse::<i32>() else { continue };
            let mut pl = PlaneState::default();
            pl.visible = p_node.get_int("表示中か", 1) != 0;
            pl.plane_x = Tween::constant(p_node.get_int("X座標", 0) as f32);
            pl.plane_y = Tween::constant(p_node.get_int("Y座標", 0) as f32);
            pl.scroll_x = Tween::constant(p_node.get_int("スクロールX座標", 0) as f32);
            pl.scroll_y = Tween::constant(p_node.get_int("スクロールY座標", 0) as f32);
            planes.insert(pid, pl);
        }
    }
    planes.entry(0).or_default();
    if let Some(v_all) = state.child("ビジュアルCG") {
        for (pkey, v_root) in &v_all.children {
            let Ok(pid) = pkey.parse::<i32>() else { continue };
            let vis_no = v_root.get_int("番号", -1);
            if vis_no >= 0 {
                let pl = planes.entry(pid).or_default();
                pl.visual_no = vis_no;
                let mut vis_sx = 0;
                let mut vis_sy = 0;
                if let Some(v) = db.and_then(|d| d.visuals.get(vis_no as usize)) {
                    pl.base_file = v.base_file.clone();
                    pl.parts_file = v.parts_file.clone();
                    pl.parts_x = v.parts_x;
                    pl.parts_y = v.parts_y;
                    pl.visual_r = v.r;
                    pl.visual_g = v.g;
                    pl.visual_b = v.b;
                    pl.move_rate_x = if v.move_rate_x > 0 { v.move_rate_x } else { 100 };
                    pl.move_rate_y = if v.move_rate_y > 0 { v.move_rate_y } else { 100 };
                    vis_sx = v.scroll_x;
                    vis_sy = v.scroll_y;
                }
                pl.visual_scroll_x = -vis_sx as f32;
                pl.visual_scroll_y = -vis_sy as f32;
                pl.move_x = Tween::constant(v_root.get_int("X座標", 0) as f32);
                pl.move_y = Tween::constant(v_root.get_int("Y座標", 0) as f32);
                pl.zoom_x = Tween::constant(to_zoom_pct(v_root.get_int("X軸拡大率", zoom_default)));
                pl.zoom_y = Tween::constant(to_zoom_pct(v_root.get_int("Y軸拡大率", zoom_default)));
                pl.zoom_cx = v_root.get_int("X軸中心座標", screen_w / 2) as f32;
                pl.zoom_cy = v_root.get_int("Y軸中心座標", screen_h / 2) as f32;
                pl.filter = v_root.get_int("フィルタ", FILTER_NORMAL);
                pl.filter_r = v_root.get_int("パラメータ1", 100);
                pl.filter_g = v_root.get_int("パラメータ2", 100);
                pl.filter_b = v_root.get_int("パラメータ3", 100);
                let fp = v_root.get_int("描画パラメータ", 256);
                pl.fade_param = Tween::constant(((fp as f32 / 256.0) * 100.0).clamp(0.0, 100.0));
                pl.visible = true;
            }
        }
    }

    // Standing characters (per plane)
    let mut stands = BTreeMap::new();
    if let Some(st_all) = state.child("立ちキャラ") {
        for (pkey, st_plane) in &st_all.children {
            let Ok(pid) = pkey.parse::<i32>() else { continue };
            for (slot_key, sn) in &st_plane.children {
                let Ok(slot) = slot_key.parse::<i32>() else { continue };
                let sno = sn.get_int("番号", -1);
                let fp = sn.get_int("描画パラメータ", 256);
                if sno < 0 || fp <= 0 {
                    continue;
                }
                if let Some(d) = db {
                    if let Some(sdef) = d.stands.get(sno as usize) {
                        let sp = d.get_stand_pos(slot);
                        let mut st = StandState::default();
                        st.slot = slot;
                        st.plane_id = pid;
                        st.stand_no = sno;
                        st.char_no = sdef.char_no;
                        st.spm_file = sdef.spm_file.clone();
                        st.anim_no = sdef.anim_no;
                        st.pat_no = sdef.pat_no;
                        st.base_x = sp.x as f32;
                        st.base_y = (sp.y + d.stand_add_y) as f32;
                        st.move_x = Tween::constant(sn.get_int("X座標", 0) as f32);
                        st.move_y = Tween::constant(sn.get_int("Y座標", 0) as f32);
                        st.zoom_x = Tween::constant(to_zoom_pct(sn.get_int("X軸拡大率", zoom_default)));
                        st.zoom_y = Tween::constant(to_zoom_pct(sn.get_int("Y軸拡大率", zoom_default)));
                        st.fade_param = Tween::constant(((fp as f32 / 256.0) * 100.0).clamp(0.0, 100.0));
                        st.filter = sn.get_int("フィルタ", FILTER_NORMAL);
                        st.filter_r = sn.get_int("パラメータ1", 100);
                        st.filter_g = sn.get_int("パラメータ2", 100);
                        st.filter_b = sn.get_int("パラメータ3", 100);
                        stands.insert(pk(pid, slot), st);
                    }
                }
            }
        }
    }

    // Scene objects (per plane)
    let mut objects = BTreeMap::new();
    if let Some(obj_all) = state.child("オブジェクト") {
        for (pkey, obj_plane) in &obj_all.children {
            let Ok(pid) = pkey.parse::<i32>() else { continue };
            for (oid_key, on) in &obj_plane.children {
                let Ok(oid) = oid_key.parse::<i32>() else { continue };
                let fname = on.get_str("ファイル名");
                if fname.is_empty() {
                    continue;
                }
                let x = on.get_int("X座標", 0) as f32;
                let y = on.get_int("Y座標", 0) as f32;
                let attr = on.get_int("属性", 0);
                let low = fname.to_ascii_lowercase();
                let kind = if low.ends_with(".spm") {
                    ObjectKind::Anime {
                        spm: fname,
                        anim_no: on.get_int("アニメ番号", 0),
                        pat_override: on.get_int("パターン番号", -1),
                        elapsed_ms: 0.0,
                        looping: true,
                        paused: false,
                    }
                } else if low.ends_with(".wmv")
                    || low.ends_with(".mpg")
                    || low.ends_with(".mp4")
                    || low.ends_with(".avi")
                {
                    ObjectKind::Movie {
                        file: fname,
                        volume: (on.get_int("音量", 255) * 100 / 255).clamp(0, 100),
                        looping: true,
                        paused: false,
                    }
                } else {
                    ObjectKind::Image { file: fname }
                };
                let mut obj = SceneObject::new(oid, pid, kind, x, y, attr);
                obj.zoom_x = Tween::constant(to_zoom_pct(on.get_int("X軸拡大率", zoom_default)));
                obj.zoom_y = Tween::constant(to_zoom_pct(on.get_int("Y軸拡大率", zoom_default)));
                let fp = on.get_int("描画パラメータ", 256);
                obj.fade_type = FADE_ALPHA;
                obj.fade_param = Tween::constant(((fp as f32 / 256.0) * 100.0).clamp(0.0, 100.0));
                objects.insert(pk(pid, oid), obj);
            }
        }
    }

    let mut effects = ScreenEffects::default();
    effects.fade_level = Tween::constant(100.0);
    effects.zoom_x = Tween::constant(to_zoom_pct(state.get_int("X軸拡大率", zoom_default)));
    effects.zoom_y = Tween::constant(to_zoom_pct(state.get_int("Y軸拡大率", zoom_default)));
    effects.zoom_cx = Tween::constant(state.get_int("X軸中心座標", screen_w / 2) as f32);
    effects.zoom_cy = Tween::constant(state.get_int("Y軸中心座標", screen_h / 2) as f32);

    let face_file = if stand_no >= 0 {
        db.and_then(|d| d.stands.get(stand_no as usize))
            .map(|s| {
                if s.face_file.is_empty() {
                    String::new()
                } else {
                    let cand = format!("{}{}", db.unwrap().ui.face_prefix, s.face_file);
                    if vfs.and_then(|v| v.read_image(&cand)).is_some() {
                        cand
                    } else {
                        s.face_file.clone()
                    }
                }
            })
            .unwrap_or_default()
    } else {
        String::new()
    };

    let scene = SceneSnapshot {
        cur_plane: state.get_int("プレーン番号", 0),
        planes,
        stands,
        objects,
        object_groups: BTreeMap::new(),
        effects,
        screen_blank_black: false,
        screen_blank_white: false,
        window_open: !raw_msg.is_empty(),
        window_type: win_type,
        window_pattern: win_pat,
        last_char_no: char_no,
        last_stand_no: stand_no,
        last_face_file: face_file,
        last_raw_speaker: speaker.clone(),
        last_raw_message: raw_msg.clone(),
        face_visible: true,
    };

    let clean_excerpt = clean_inline_with_names(&raw_msg, &player_names, &player_name_changed)
        .replace('\n', " ")
        .trim()
        .to_owned();
    let clean_speaker = clean_inline_with_names(&speaker, &player_names, &player_name_changed)
        .trim()
        .to_owned();

    Some(SaveSlotData {
        slot: target_slot,
        timestamp_unix: 0,
        timestamp_str,
        speaker: clean_speaker,
        message_excerpt: clean_excerpt,
        script_name,
        bank_no,
        pc,
        script_label,
        script_line,
        local_ints,
        local_strs,
        global_ints,
        global_strs: Vec::new(),
        flags,
        call_stack: Vec::new(),
        bgm_no,
        event_no,
        scene,
        player_names,
        player_name_changed,
        custom_comment,
        protected: false,
        consta_enabled: false,
        consta_posts: Vec::new(),
    })
}

pub fn read_native_slot(
    path: &Path,
    slot: usize,
    vfs: Option<&NexasVfs>,
    db: Option<&GameDatabase>,
    script_cache: &mut HashMap<String, Option<NexasScript>>,
) -> Option<SaveSlotData> {
    let bytes = fs::read(path).ok()?;
    let (pc_bytes, nxeg_json) = strip_nxeg_footer(&bytes);
    if let Some(jb) = nxeg_json {
        if let Ok(mut d) = serde_json::from_slice::<SaveSlotData>(&jb) {
            d.slot = slot;
            return Some(d);
        }
    }
    parse_pc_slot_chunks_only(pc_bytes, slot, vfs, db, script_cache)
}

pub fn write_native_slot(
    path: &Path,
    data: &SaveSlotData,
    thumb_rgba: Option<(&[u8], u32, u32)>,
    vfs: Option<&NexasVfs>,
    db: Option<&GameDatabase>,
) -> bool {
    let use_utf8 = prefer_utf8_pc_save(vfs, db);
    let legacy_256_zoom = is_legacy_256_zoom_game(vfs, db);
    let from_zoom_pct = |pct: f32| -> i32 {
        if legacy_256_zoom {
            (pct * (256.0 / 100.0)).round() as i32
        } else {
            pct.round() as i32
        }
    };

    let (def_tw, def_th) = default_thumb_dims(db);
    let (tw, th, bgra_thumb) = if let Some((rgba, sw, sh)) = thumb_rgba {
        (def_tw, def_th, encode_pc_thumbnail_bgra(rgba, sw, sh, def_tw, def_th))
    } else if let Ok(existing) = fs::read(path) {
        // Preserve existing PC thumbnail when updating metadata (comment/protect/autosave)
        let (pc_old, _) = strip_nxeg_footer(&existing);
        let (old_chunks, _) = decompress_zlib_chunks_limited(pc_old, 2);
        if old_chunks.len() >= 2 {
            let enc = vfs.map(|v| v.encoding()).unwrap_or(TextEncoding::Auto);
            let mut p0 = 0usize;
            let (ow, oh) = parse_kv_node(&old_chunks[0], &mut p0, enc, 0)
                .and_then(|h| {
                    let hw = h.get_int("セーブメニューサムネイル幅", 0).max(0) as u32;
                    let hh = h.get_int("セーブメニューサムネイル高さ", 0).max(0) as u32;
                    infer_thumb_dims(old_chunks[1].len(), hw, hh, def_tw, def_th)
                })
                .unwrap_or((def_tw, def_th));
            (ow, oh, old_chunks[1].clone())
        } else {
            (def_tw, def_th, vec![0u8; (def_tw as usize) * (def_th as usize) * 4])
        }
    } else {
        (def_tw, def_th, vec![0u8; (def_tw as usize) * (def_th as usize) * 4])
    };

    let (year, mon, day, hour, min, sec) = parse_timestamp_str(&data.timestamp_str);
    let raw_msg = if !data.scene.last_raw_message.is_empty() {
        data.scene.last_raw_message.clone()
    } else {
        data.message_excerpt.clone()
    };
    let raw_speaker = if !data.scene.last_raw_speaker.is_empty() {
        data.scene.last_raw_speaker.clone()
    } else {
        data.speaker.clone()
    };

    // Chunk 0: PC Save Header KvNode
    let mut hdr = KvNode::default();
    hdr.insert_int("セーブ年", year);
    hdr.insert_int("セーブ月", mon);
    hdr.insert_int("セーブ日", day);
    hdr.insert_int("セーブ時", hour);
    hdr.insert_int("セーブ分", min);
    hdr.insert_int("セーブ秒", sec);
    hdr.insert_int("キャラクター番号", data.scene.last_char_no);
    hdr.insert_int("イベント番号", data.event_no);
    hdr.insert_int("セーブメニューサムネイル幅", tw as i32);
    hdr.insert_int("セーブメニューサムネイル高さ", th as i32);
    hdr.insert_int("セーブ情報サムネイル幅", tw as i32);
    hdr.insert_int("セーブ情報サムネイル高さ", th as i32);
    hdr.insert_str("メッセージ", &raw_msg);
    hdr.insert_str("イベント名", "");
    hdr.insert_str("セーブタグ", &data.custom_comment);
    hdr.insert_str("プレイヤー：名字", &data.player_names[0]);
    hdr.insert_str("プレイヤー：名前", &data.player_names[1]);

    // Chunk 3: PC VM & Scene State KvNode
    let mut state = KvNode::default();
    state.insert_int("プレーン番号", data.scene.cur_plane);
    state.insert_int("バンク番号", data.bank_no);
    state.insert_int("スクリプトラベル", data.script_label);
    state.insert_int("スクリプト行数", data.script_line);
    state.insert_int("BGM番号", data.bgm_no);
    state.insert_int("イベント番号", data.event_no);
    state.insert_int("キャラクター番号", data.scene.last_char_no);
    state.insert_int("表情番号", data.scene.last_stand_no);
    state.insert_int("ウィンドウタイプ", data.scene.window_type);
    state.insert_int("ウィンドウパターン", data.scene.window_pattern);
    state.insert_int("フィルタタイプ", FILTER_NORMAL);
    state.insert_int("フィルタパラメータ1", 100);
    state.insert_int("フィルタパラメータ2", 100);
    state.insert_int("フィルタパラメータ3", 100);
    state.insert_int("X軸拡大率", from_zoom_pct(data.scene.effects.zoom_x.value()));
    state.insert_int("Y軸拡大率", from_zoom_pct(data.scene.effects.zoom_y.value()));
    state.insert_int("X軸中心座標", data.scene.effects.zoom_cx.value().round() as i32);
    state.insert_int("Y軸中心座標", data.scene.effects.zoom_cy.value().round() as i32);
    state.insert_int("メニュー表示", 1);
    state.insert_int("セーブ無効", 0);
    state.insert_int("数値変数サイズ", data.local_ints.len() as i32);
    state.insert_int("文字列変数サイズ", data.local_strs.len() as i32);
    state.insert_int("グローバル数値変数サイズ", data.global_ints.len() as i32);

    state.insert_str("スクリプトファイル名", &data.script_name);
    state.insert_str("システムファイル名", "System.dat");
    state.insert_str("名前", &raw_speaker);
    state.insert_str("メッセージ", &raw_msg);
    state.insert_str("セーブタグ", &data.custom_comment);
    state.insert_str("イベント名", "");
    state.insert_str("プレイヤー：名字", &data.player_names[0]);
    state.insert_str("プレイヤー：名前", &data.player_names[1]);
    state.insert_str("プレイヤー：ニックネーム", &data.player_names[2]);

    let encode_i32_vec = |v: &[i32]| -> Vec<u8> {
        let mut b = Vec::with_capacity(v.len() * 4);
        for &x in v {
            b.extend_from_slice(&x.to_le_bytes());
        }
        b
    };
    state.insert_blob("数値変数", encode_i32_vec(&data.local_ints));
    state.insert_blob("グローバル数値変数", encode_i32_vec(&data.global_ints));

    let mut str_vars = KvNode::default();
    for (i, s) in data.local_strs.iter().enumerate() {
        if !s.is_empty() {
            str_vars.insert_str(&i.to_string(), s);
        }
    }
    state.push_child("文字列変数", str_vars);

    let mut flag_node = KvNode::default();
    for (&fid, &val) in &data.flags {
        if val != 0 {
            flag_node.insert_int(&fid.to_string(), val);
        }
    }
    state.push_child("フラグ", flag_node);

    // Planes + Visual CGs
    let mut plane_root = KvNode::default();
    let mut vis_root = KvNode::default();
    for (&pid, pl) in &data.scene.planes {
        let mut pn = KvNode::default();
        pn.insert_int("表示中か", i32::from(pl.visible));
        pn.insert_int("X座標", pl.plane_x.value().round() as i32);
        pn.insert_int("Y座標", pl.plane_y.value().round() as i32);
        pn.insert_int("スクロールX座標", pl.scroll_x.value().round() as i32);
        pn.insert_int("スクロールY座標", pl.scroll_y.value().round() as i32);
        plane_root.push_child(pid.to_string(), pn);

        let mut vn = KvNode::default();
        vn.insert_int("番号", pl.visual_no);
        vn.insert_int("X座標", pl.move_x.value().round() as i32);
        vn.insert_int("Y座標", pl.move_y.value().round() as i32);
        vn.insert_int("X軸拡大率", from_zoom_pct(pl.zoom_x.value()));
        vn.insert_int("Y軸拡大率", from_zoom_pct(pl.zoom_y.value()));
        vn.insert_int("X軸中心座標", pl.zoom_cx.round() as i32);
        vn.insert_int("Y軸中心座標", pl.zoom_cy.round() as i32);
        vn.insert_int(
            "描画パラメータ",
            ((pl.fade_param.value() / 100.0) * 256.0).round().clamp(0.0, 256.0) as i32,
        );
        vn.insert_int("フィルタ", pl.filter);
        vn.insert_int("パラメータ1", pl.filter_r);
        vn.insert_int("パラメータ2", pl.filter_g);
        vn.insert_int("パラメータ3", pl.filter_b);
        vis_root.push_child(pid.to_string(), vn);
    }
    state.push_child("プレーン", plane_root);
    state.push_child("ビジュアルCG", vis_root);

    // Standing characters (grouped per plane)
    let mut stand_root = KvNode::default();
    let mut stand_planes: BTreeMap<i32, KvNode> = BTreeMap::new();
    for st in data.scene.stands.values() {
        let mut sn = KvNode::default();
        sn.insert_int("番号", st.stand_no);
        sn.insert_int("X座標", st.move_x.value().round() as i32);
        sn.insert_int("Y座標", st.move_y.value().round() as i32);
        sn.insert_int("X軸拡大率", from_zoom_pct(st.zoom_x.value()));
        sn.insert_int("Y軸拡大率", from_zoom_pct(st.zoom_y.value()));
        sn.insert_int(
            "描画パラメータ",
            ((st.fade_param.value() / 100.0) * 256.0).round().clamp(0.0, 256.0) as i32,
        );
        sn.insert_int("フィルタ", st.filter);
        sn.insert_int("パラメータ1", st.filter_r);
        sn.insert_int("パラメータ2", st.filter_g);
        sn.insert_int("パラメータ3", st.filter_b);
        stand_planes
            .entry(st.plane_id)
            .or_default()
            .push_child(st.slot.to_string(), sn);
    }
    stand_planes.entry(0).or_default();
    for (pid, node) in stand_planes {
        stand_root.push_child(pid.to_string(), node);
    }
    state.push_child("立ちキャラ", stand_root);

    // Scene objects (grouped per plane)
    let mut obj_root = KvNode::default();
    let mut obj_planes: BTreeMap<i32, KvNode> = BTreeMap::new();
    for obj in data.scene.objects.values() {
        let mut on = KvNode::default();
        match &obj.kind {
            ObjectKind::Image { file } => {
                on.insert_str("ファイル名", file);
            }
            ObjectKind::Anime {
                spm,
                anim_no,
                pat_override,
                ..
            } => {
                on.insert_str("ファイル名", spm);
                on.insert_int("アニメ番号", *anim_no);
                on.insert_int("パターン番号", *pat_override);
            }
            ObjectKind::Movie { file, volume, .. } => {
                on.insert_str("ファイル名", file);
                on.insert_int("音量", ((*volume).clamp(0, 100) * 255) / 100);
            }
            ObjectKind::Text { .. }
            | ObjectKind::FillRect { .. }
            | ObjectKind::Visual { .. }
            | ObjectKind::Stand { .. } => continue,
        }
        on.insert_int("X座標", obj.x.value().round() as i32);
        on.insert_int("Y座標", obj.y.value().round() as i32);
        on.insert_int("属性", obj.attr);
        on.insert_int("X軸拡大率", from_zoom_pct(obj.zoom_x.value()));
        on.insert_int("Y軸拡大率", from_zoom_pct(obj.zoom_y.value()));
        on.insert_int(
            "描画パラメータ",
            ((obj.fade_param.value() / 100.0) * 256.0).round().clamp(0.0, 256.0) as i32,
        );
        obj_planes
            .entry(obj.plane_id)
            .or_default()
            .push_child(obj.id.to_string(), on);
    }
    obj_planes.entry(0).or_default();
    for (pid, node) in obj_planes {
        obj_root.push_child(pid.to_string(), node);
    }
    state.push_child("オブジェクト", obj_root);

    // Assemble standard 4-chunk Windows PC Save*.dat + optional NXEG footer
    let c0_raw = encode_kv_node(&hdr, use_utf8);
    let c3_raw = encode_kv_node(&state, use_utf8);

    let mut out = Vec::with_capacity(c0_raw.len() + bgra_thumb.len() * 2 + c3_raw.len() + 2048);
    append_zlib_chunk(&mut out, &c0_raw);
    append_zlib_chunk(&mut out, &bgra_thumb);
    append_zlib_chunk(&mut out, &bgra_thumb);
    append_zlib_chunk(&mut out, &c3_raw);

    if let Ok(json) = serde_json::to_vec(data) {
        append_nxeg_footer(&mut out, &json);
    }

    write_file_atomic(path, &out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::SaveManager;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("nexegs_test_{tag}_{nanos}"));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn test_native_pc_config_playername_and_slot_roundtrip() {
        let dir = unique_tmp_dir("pc_roundtrip");
        let mgr = SaveManager::new(&dir);

        // 1. Config.dat + PlayerName.dat roundtrip
        let mut g = PersistentGlobalData::default();
        g.system_flags.insert(12, 1);
        g.system_flags.insert(5, 1);
        g.bgm_flags.insert(8, 1);
        g.cg_flags.insert(1386, 1);
        g.player_names = ["Lya".into(), "Thirex".into(), "Gemini".into()];
        g.player_name_changed = [true, true, true];
        g.config.text_speed = 28;
        mgr.save_global(&g);

        assert!(dir.join("Config.dat").is_file());
        assert!(dir.join("PlayerName.dat").is_file());

        let g2 = mgr.load_global();
        assert_eq!(g2.system_flags.get(&12), Some(&1));
        assert_eq!(g2.bgm_flags.get(&8), Some(&1));
        assert_eq!(g2.cg_flags.get(&1386), Some(&1));
        assert_eq!(g2.player_names, ["Lya", "Thirex", "Gemini"]);
        assert_eq!(g2.config.text_speed, 28);

        // 2. Save001.dat + AutoSave001.dat + QuickSave001.dat native format + pure PC parse
        let mut p0 = PlaneState::default();
        p0.visual_no = 1386;
        p0.visible = true;
        p0.zoom_x = Tween::constant(70.0);
        p0.zoom_y = Tween::constant(70.0);
        p0.scroll_x = Tween::constant(120.0);
        p0.scroll_y = Tween::constant(-40.0);
        let mut planes = BTreeMap::new();
        planes.insert(0, p0);
        let effects = ScreenEffects::default();

        let slot_data = SaveSlotData {
            slot: 0,
            timestamp_unix: 1_700_000_000,
            timestamp_str: "2026/12/30 12:34:56".into(),
            speaker: "蓮".into(),
            message_excerpt: "「間に合った……。」".into(),
            script_name: "01_01.bin".into(),
            bank_no: 0,
            pc: 262,
            script_label: 51,
            script_line: 81,
            local_ints: vec![1, 2, 3],
            local_strs: vec!["abc".into()],
            global_ints: vec![7, 8],
            global_strs: vec![],
            flags: HashMap::from([(10, 42)]),
            call_stack: vec![],
            bgm_no: 8,
            event_no: 0,
            scene: SceneSnapshot {
                cur_plane: 0,
                planes,
                stands: BTreeMap::new(),
                objects: BTreeMap::new(),
                object_groups: BTreeMap::new(),
                effects,
                screen_blank_black: false,
                screen_blank_white: false,
                window_open: true,
                window_type: 0,
                window_pattern: 0,
                last_char_no: 0,
                last_stand_no: -1,
                last_face_file: String::new(),
                last_raw_speaker: "蓮".into(),
                last_raw_message: "「間に合った……。」".into(),
                face_visible: true,
            },
            player_names: ["Lya".into(), "Thirex".into(), "Gemini".into()],
            player_name_changed: [true, true, true],
            custom_comment: "Gate".into(),
            protected: false,
            consta_enabled: false,
            consta_posts: vec![],
        };

        let thumb_rgba = vec![0x40, 0x80, 0xC0, 0xFF].repeat(64 * 36);
        assert!(mgr.save_slot(&slot_data, Some((&thumb_rgba, 64, 36))));
        assert!(dir.join("Save001.dat").is_file());

        // Verify pure Windows PC chunks (stripping NXEG footer) parse back cleanly
        let raw = fs::read(dir.join("Save001.dat")).unwrap();
        let (pc_only, nxeg) = strip_nxeg_footer(&raw);
        assert!(nxeg.is_some());
        let mut sc = HashMap::new();
        let parsed = parse_pc_slot_chunks_only(pc_only, 0, None, None, &mut sc).unwrap();
        assert_eq!(parsed.script_name, "01_01.bin");
        assert_eq!(parsed.script_label, 51);
        assert_eq!(parsed.script_line, 81);
        assert_eq!(parsed.flags.get(&10), Some(&42));
        assert_eq!(parsed.scene.planes.get(&0).unwrap().visual_no, 1386);
        assert!((parsed.scene.planes.get(&0).unwrap().scroll_x.value() - 120.0).abs() < 0.5);
        assert!((parsed.scene.planes.get(&0).unwrap().scroll_y.value() + 40.0).abs() < 0.5);

        // Verify thumbnail readback + comment/protect/swap preserve thumbnail & zero json/png clutter
        let (tr, tw, th) = mgr.load_slot_thumbnail_rgba(0).unwrap();
        assert_eq!((tw, th), (192, 108));
        assert_eq!(tr[0..4], [0x40, 0x80, 0xC0, 0xFF]);

        assert!(mgr.update_comment(0, "Updated".into()));
        assert_eq!(mgr.toggle_protect_slot(0), Some(true));
        let meta = mgr.get_slot_meta(0).unwrap();
        assert_eq!(meta.custom_comment, "Updated");
        assert!(meta.protected);
        assert!(mgr.load_slot_thumbnail_rgba(0).is_some());

        assert!(mgr.swap_slots(0, 1));
        assert!(!mgr.has_slot(0));
        assert!(mgr.has_slot(1));
        assert!(dir.join("Save002.dat").is_file());
        assert!(mgr.load_slot_thumbnail_rgba(1).is_some());

        // Zero .json or .png files in Save/
        for e in fs::read_dir(&dir).unwrap().filter_map(Result::ok) {
            let nm = e.file_name().to_string_lossy().to_ascii_lowercase();
            assert!(!nm.ends_with(".json") && !nm.ends_with(".png"), "unexpected file {nm}");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_pc_config_chunk0_touch_and_mouse_sync() {
        // Optional read-only check against local PC save folders via NEXAS_TEST_SAVES_DIR.
        let Ok(docs_root) = std::env::var("NEXAS_TEST_SAVES_DIR") else {
            return;
        };
        let root = Path::new(&docs_root);
        let nek_dir = root.join("ENTERGRAM").join("根クラ").join("Save");
        if nek_dir.join("Config.dat").is_file() {
            let (data, _) = read_native_config(&nek_dir, None, None);
            assert_eq!(
                data.config.touch_cmds,
                vec![15, 4, 7, 5, 25, 11, 12, 10, 3, 24],
                "Nekura PC Config.dat touch_cmds must match native layout"
            );
        }
        let ai_cfg = root.join("GIGA").join("Aikiss").join("Save").join("Config.dat");
        if ai_cfg.is_file() {
            let tmp = unique_tmp_dir("aikiss_cfg_rt");
            fs::copy(&ai_cfg, tmp.join("Config.dat")).unwrap();
            let (mut g1, p1) = read_native_config(&tmp, None, None);
            assert_eq!(g1.system_flags.get(&12), Some(&1));
            let extra_cnt = p1.extra_chunks.len();
            assert!(extra_cnt >= 4);
            // Simulate System.bin@0015 SetSystemFlg(4, 0, 1) write-back
            g1.system_flags.insert(4, 0);
            write_native_config(&tmp, &g1, &p1, None, None);
            let (g2, p2) = read_native_config(&tmp, None, None);
            assert_eq!(g2.system_flags.get(&12), Some(&1));
            assert_eq!(p2.extra_chunks.len(), extra_cnt);
            let _ = fs::remove_dir_all(&tmp);
        }
    }
}
