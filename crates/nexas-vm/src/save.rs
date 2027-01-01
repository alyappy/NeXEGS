use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use nexas_assets::{GameDatabase, NexasVfs, TextEncoding};
use nexas_script::NexasScript;
use serde::{Deserialize, Serialize};

use crate::pc_save::{
    read_native_config, read_native_slot, read_native_slot_meta, read_native_slot_thumb_rgba,
    resolve_file_ci, slot_filename, write_native_config, write_native_slot, RawPcConfigPreserve,
};
use crate::scene::SceneSnapshot;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserConfig {
    pub window_alpha: i32,     // 0..=32
    pub text_speed: i32,       // 0..=32 (higher = faster, 32 = instant)
    pub auto_speed: i32,       // 0..=32
    pub skip_all_text: bool,
    pub master_vol: f32,
    pub bgm_vol: f32,
    pub se_vol: f32,
    pub voice_vol: f32,
    pub sys_vol: f32,
    pub cursor_mode: bool,     // Virtual trackpad cursor mode vs direct touch input
    pub cursor_speed: f32,
    pub control_bar_locked: bool,
    #[serde(default = "default_true")]
    pub show_help_chip: bool,
    #[serde(default = "default_true")]
    pub show_already_icon: bool,
    #[serde(default = "default_true")]
    pub show_wait_icon: bool,
    #[serde(default)]
    pub show_msg_line: bool,
    #[serde(default = "default_half")]
    pub effect_speed: f32,
    #[serde(default = "default_half")]
    pub voice_speed: f32,
    #[serde(default = "default_one")]
    pub skip_speed: f32,
    #[serde(default)]
    pub font_index: usize,
    #[serde(default)]
    pub system_voice_idx: usize,
    #[serde(default)]
    pub char_voice_vol: HashMap<usize, f32>,
    #[serde(default)]
    pub char_voice_enabled: HashMap<usize, bool>,
    #[serde(default)]
    pub option_flags: HashMap<String, i32>,
    #[serde(default)]
    pub mouse_cmds: Vec<i32>,
    #[serde(default)]
    pub touch_cmds: Vec<i32>,
    #[serde(default)]
    pub gamepad_cmds: Vec<i32>,
    #[serde(default)]
    pub keyboard_cmds: Vec<i32>,
    #[serde(default = "default_lang_jp")]
    pub ui_language: i32,
    #[serde(default = "default_lang_jp")]
    pub script_language: i32,
}

fn default_true() -> bool { true }
fn default_one() -> f32 { 1.0 }
fn default_half() -> f32 { 0.5 }
fn default_lang_jp() -> i32 { 1 }

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            window_alpha: 26,
            text_speed: 22,
            auto_speed: 16,
            skip_all_text: true,
            master_vol: 1.0,
            bgm_vol: 0.78,
            se_vol: 0.85,
            voice_vol: 1.0,
            sys_vol: 0.8,
            cursor_mode: false,
            cursor_speed: 1.35,
            control_bar_locked: true,
            show_help_chip: true,
            show_already_icon: true,
            show_wait_icon: true,
            show_msg_line: false,
            effect_speed: 0.5,
            voice_speed: 0.5,
            skip_speed: 1.0,
            font_index: 0,
            system_voice_idx: 0,
            char_voice_vol: HashMap::new(),
            char_voice_enabled: HashMap::new(),
            option_flags: HashMap::new(),
            mouse_cmds: Vec::new(),
            touch_cmds: Vec::new(),
            gamepad_cmds: Vec::new(),
            keyboard_cmds: Vec::new(),
            ui_language: 1,
            script_language: 1,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PersistentGlobalData {
    pub system_flags: HashMap<i32, i32>,
    pub cg_flags: HashMap<i32, i32>,
    pub bgm_flags: HashMap<i32, i32>,
    pub replay_flags: HashMap<i32, i32>,
    pub event_flags: HashMap<i32, i32>,
    pub voice_char_flags: HashMap<i32, i32>,
    pub read_messages: HashSet<u64>,
    pub config: UserConfig,
    #[serde(default)]
    pub player_names: [String; 3],
    #[serde(default)]
    pub player_name_changed: [bool; 3],
    #[serde(default)]
    pub last_saved_slot: Option<usize>,
    #[serde(default)]
    pub consta_posts: Vec<String>,
    #[serde(default)]
    pub consta_read_posts: HashSet<String>,
    #[serde(default)]
    pub consta_liked_posts: HashSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedFrame {
    pub script_name: String,
    pub bank_no: i32,
    pub pc: usize,
    pub local_ints: Vec<i32>,
    pub local_strs: Vec<String>,
    #[serde(default = "default_true")]
    pub restore_vars: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveSlotData {
    pub slot: usize,
    pub timestamp_unix: u64,
    pub timestamp_str: String,
    pub speaker: String,
    pub message_excerpt: String,
    pub script_name: String,
    pub bank_no: i32,
    pub pc: usize,
    #[serde(default)]
    pub script_label: i32,
    #[serde(default)]
    pub script_line: i32,
    pub local_ints: Vec<i32>,
    pub local_strs: Vec<String>,
    pub global_ints: Vec<i32>,
    pub global_strs: Vec<String>,
    pub flags: HashMap<i32, i32>,
    pub call_stack: Vec<SavedFrame>,
    pub bgm_no: i32,
    pub event_no: i32,
    pub scene: SceneSnapshot,
    #[serde(default)]
    pub player_names: [String; 3],
    #[serde(default)]
    pub player_name_changed: [bool; 3],
    #[serde(default)]
    pub custom_comment: String,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub consta_enabled: bool,
    #[serde(default)]
    pub consta_posts: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SaveSlotMeta {
    pub slot: usize,
    pub timestamp_str: String,
    pub speaker: String,
    pub message_excerpt: String,
    pub custom_comment: String,
    pub event_name: String,
    pub player_name: String,
    pub protected: bool,
    pub has_thumb: bool,
}

pub struct SaveManager {
    save_dir: PathBuf,
    vfs: Option<Arc<NexasVfs>>,
    db: Option<Arc<GameDatabase>>,
    pc_config_preserve: Mutex<RawPcConfigPreserve>,
    script_cache: Mutex<HashMap<String, Option<NexasScript>>>,
    meta_cache: Mutex<HashMap<usize, Option<SaveSlotMeta>>>,
    slot_revisions: Mutex<HashMap<usize, u64>>,
    rev_counter: AtomicU64,
}

impl SaveManager {
    pub fn new<P: AsRef<Path>>(save_dir: P) -> Self {
        let dir = save_dir.as_ref().to_path_buf();
        let _ = fs::create_dir_all(&dir);
        Self {
            save_dir: dir,
            vfs: None,
            db: None,
            pc_config_preserve: Mutex::new(RawPcConfigPreserve::default()),
            script_cache: Mutex::new(HashMap::new()),
            meta_cache: Mutex::new(HashMap::new()),
            slot_revisions: Mutex::new(HashMap::new()),
            rev_counter: AtomicU64::new(1),
        }
    }

    pub fn new_with_game<P: AsRef<Path>>(
        save_dir: P,
        vfs: Arc<NexasVfs>,
        db: Arc<GameDatabase>,
    ) -> Self {
        let dir = save_dir.as_ref().to_path_buf();
        let _ = fs::create_dir_all(&dir);
        Self {
            save_dir: dir,
            vfs: Some(vfs),
            db: Some(db),
            pc_config_preserve: Mutex::new(RawPcConfigPreserve::default()),
            script_cache: Mutex::new(HashMap::new()),
            meta_cache: Mutex::new(HashMap::new()),
            slot_revisions: Mutex::new(HashMap::new()),
            rev_counter: AtomicU64::new(1),
        }
    }

    pub fn save_dir(&self) -> &Path {
        &self.save_dir
    }

    pub fn config_path(&self) -> PathBuf {
        resolve_file_ci(&self.save_dir, "Config.dat")
    }

    pub fn player_name_path(&self) -> PathBuf {
        resolve_file_ci(&self.save_dir, "PlayerName.dat")
    }

    pub fn slot_path(&self, slot: usize) -> PathBuf {
        resolve_file_ci(&self.save_dir, &slot_filename(slot))
    }

    fn bump_slot(&self, slot: usize) {
        if let Ok(mut mc) = self.meta_cache.lock() {
            mc.remove(&slot);
        }
        let rev = self.rev_counter.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut sr) = self.slot_revisions.lock() {
            sr.insert(slot, rev);
        }
    }

    pub fn slot_revision(&self, slot: usize) -> u64 {
        self.slot_revisions
            .lock()
            .ok()
            .and_then(|sr| sr.get(&slot).copied())
            .unwrap_or(0)
    }

    pub fn load_global(&self) -> PersistentGlobalData {
        let (mut data, preserve) = read_native_config(
            &self.save_dir,
            self.vfs.as_deref(),
            self.db.as_deref(),
        );
        if let Ok(mut p) = self.pc_config_preserve.lock() {
            *p = preserve;
        }
        // When opening an existing PC Save folder whose Config.dat has no NXEG last_saved_slot yet,
        // automatically locate the newest Save*.dat by timestamp so the native NEW. badge matches PC.
        if data.last_saved_slot.is_none() {
            let mut newest: Option<(usize, String)> = None;
            for slot in 0..156usize {
                if !self.has_slot(slot) {
                    continue;
                }
                if let Some(meta) = self.get_slot_meta(slot) {
                    if !meta.timestamp_str.is_empty()
                        && newest
                            .as_ref()
                            .is_none_or(|(_, best_ts)| meta.timestamp_str > *best_ts)
                    {
                        newest = Some((slot, meta.timestamp_str));
                    }
                }
            }
            if let Some((slot, _)) = newest {
                data.last_saved_slot = Some(slot);
            }
        }
        data
    }

    pub fn save_global(&self, data: &PersistentGlobalData) {
        let preserve = self
            .pc_config_preserve
            .lock()
            .map(|p| p.clone())
            .unwrap_or_default();
        write_native_config(
            &self.save_dir,
            data,
            &preserve,
            self.vfs.as_deref(),
            self.db.as_deref(),
        );
    }

    pub fn save_slot(&self, data: &SaveSlotData, thumb_rgba: Option<(&[u8], u32, u32)>) -> bool {
        let _ = fs::create_dir_all(&self.save_dir);
        let ok = write_native_slot(
            &self.slot_path(data.slot),
            data,
            thumb_rgba,
            self.vfs.as_deref(),
            self.db.as_deref(),
        );
        if ok {
            self.bump_slot(data.slot);
        }
        ok
    }

    pub fn load_slot(&self, slot: usize) -> Option<SaveSlotData> {
        let path = self.slot_path(slot);
        let mut cache = self.script_cache.lock().ok()?;
        read_native_slot(
            &path,
            slot,
            self.vfs.as_deref(),
            self.db.as_deref(),
            &mut cache,
        )
    }

    pub fn load_slot_thumbnail_rgba(&self, slot: usize) -> Option<(Vec<u8>, u32, u32)> {
        let path = self.slot_path(slot);
        let enc = self
            .vfs
            .as_deref()
            .map(|v| v.encoding())
            .unwrap_or(TextEncoding::Auto);
        let (def_w, def_h) = self
            .db
            .as_deref()
            .map(|d| {
                (
                    d.ui.save_thumb_w.clamp(64, 512) as u32,
                    d.ui.save_thumb_h.clamp(48, 320) as u32,
                )
            })
            .unwrap_or((192, 108));
        read_native_slot_thumb_rgba(&path, enc, def_w, def_h)
    }

    pub fn has_slot(&self, slot: usize) -> bool {
        self.slot_path(slot).is_file()
    }

    pub fn delete_slot(&self, slot: usize) -> bool {
        let removed = fs::remove_file(self.slot_path(slot)).is_ok();
        if removed {
            self.bump_slot(slot);
        }
        removed
    }

    pub fn swap_slots(&self, a: usize, b: usize) -> bool {
        if a == b {
            return false;
        }
        let pa = self.slot_path(a);
        let pb = self.slot_path(b);
        let has_a = pa.is_file();
        let has_b = pb.is_file();
        if !has_a && !has_b {
            return false;
        }
        let tmp = self.save_dir.join("_swap_tmp.dat");
        let _ = fs::remove_file(&tmp);
        if has_a && fs::rename(&pa, &tmp).is_err() {
            return false;
        }
        if has_b && fs::rename(&pb, &pa).is_err() {
            if has_a {
                let _ = fs::rename(&tmp, &pa);
            }
            return false;
        }
        if has_a {
            let _ = fs::rename(&tmp, &pb);
        }
        self.bump_slot(a);
        self.bump_slot(b);
        true
    }

    pub fn update_comment(&self, slot: usize, comment: String) -> bool {
        let Some(mut d) = self.load_slot(slot) else {
            return false;
        };
        d.custom_comment = comment;
        self.save_slot(&d, None)
    }

    pub fn toggle_protect_slot(&self, slot: usize) -> Option<bool> {
        let mut d = self.load_slot(slot)?;
        d.protected = !d.protected;
        if self.save_slot(&d, None) {
            Some(d.protected)
        } else {
            None
        }
    }

    pub fn get_slot_meta(&self, slot: usize) -> Option<SaveSlotMeta> {
        if let Ok(mc) = self.meta_cache.lock() {
            if let Some(cached) = mc.get(&slot) {
                return cached.clone();
            }
        }
        let path = self.slot_path(slot);
        let enc = self
            .vfs
            .as_deref()
            .map(|v| v.encoding())
            .unwrap_or(TextEncoding::Auto);
        let meta = if path.is_file() {
            read_native_slot_meta(&path, slot, enc)
        } else {
            None
        };
        if let Ok(mut mc) = self.meta_cache.lock() {
            mc.insert(slot, meta.clone());
        }
        meta
    }

    pub fn now_timestamp() -> (u64, String) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Simple UTC calendar formatting with seconds matching PC NeXAS (YYYY/MM/DD HH:MM:SS)
        let days = (secs / 86400) as i64;
        let rem = secs % 86400;
        let hh = rem / 3600;
        let mm = (rem % 3600) / 60;
        let ss = rem % 60;
        let (y, m, d) = civil_from_days(days);
        (secs, format!("{y:04}/{m:02}/{d:02} {hh:02}:{mm:02}:{ss:02}"))
    }
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m as i64, d as i64)
}
