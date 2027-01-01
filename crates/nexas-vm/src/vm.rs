use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use nexas_assets::{
    append_message_segment, clean_inline_with_names, fnv1a_lower_hash, format_message_with_names,
    strip_extension, strip_path, to_lower_ascii, DatTable, GameDatabase, MsgTokenKind, NexasVfs,
    SpmBounds, SpmModel,
};
use nexas_script::{FuncId, FuncMapper, NexasScript, ScriptModule};

use crate::audio::AudioMixer;
use crate::save::{PersistentGlobalData, SaveManager, SaveSlotData, SavedFrame};
use crate::scene::{
    decode_nexas_time, pk, video_key, AsyncTaskStep, AsyncTaskTrack, BackLogEntry,
    CheckWindowAction, ChoiceItem, FullscreenMovieState, InfoMsgKind, MessageState, ObjectGroup,
    ObjectKind, OverlayState, ParticleItem, PendingTextEdit, PlaneState, ProduceHudState,
    SaveToolMode, SceneKey, SceneObject, SceneSnapshot, ScreenEffects, ScreenTransition,
    StandState, TransitionKind, Tween, FADE_ALPHA, FILTER_NORMAL, NOCHANGEVALUE,
    OBJATTR_ANIMEENDDELETE, OBJATTR_BG_MOVIE, OBJATTR_MASK, OBJATTR_NOLINKPLANE,
    OBJATTR_NOLOOPANIME, OBJATTR_NOSCROLL, OBJATTR_RANDOMANIME,
};
use crate::video::{VideoManager, FULLSCREEN_MOVIE_ID};

pub const DEFAULT_ARG: i32 = 99999;

// SELECTBUTTON_* callback event codes from Script/script.h
pub const SELECTBUTTON_SETFOCUS: i32 = 0;
pub const SELECTBUTTON_DELFOCUS: i32 = 1;
pub const SELECTBUTTON_SELECT: i32 = 2;
pub const SELECTBUTTON_CANCEL: i32 = 3;
pub const SELECTBUTTON_TIMELIMIT: i32 = 4;
pub const SELECTBUTTON_WHEELUP: i32 = 5;
pub const SELECTBUTTON_WHEELDOWN: i32 = 6;

// SYSTEMSE_* constants from Script/script.h
pub const SYSTEMSE_CURSOR: i32 = 0;
pub const SYSTEMSE_SELECT: i32 = 1;
pub const SYSTEMSE_CANCEL: i32 = 2;
pub const SYSTEMSE_FAIL: i32 = 3;
pub const SYSTEMSE_MENU: i32 = 4;
pub const SYSTEMSE_SAVE: i32 = 5;
pub const SYSTEMSE_LOAD: i32 = 6;

pub const DISABLE_SYSTEMSE_CURSOR: u32 = 0x01;
pub const DISABLE_SYSTEMSE_SELECT: u32 = 0x02;

/// Provides live image/SPM bounds and pixel-alpha hit testing to the VM.
pub trait AssetMetrics {
    fn image_size(&mut self, name: &str) -> (i32, i32);
    fn image_alpha_at(&mut self, name: &str, x: i32, y: i32) -> u8;
    fn spm_bounds(&mut self, spm_name: &str, anim_no: i32, pat_override: i32) -> SpmBounds;
    fn spm_layer_rects(&mut self, spm_name: &str, anim_no: i32, pat_override: i32) -> Vec<SpmBounds>;
    fn spm_anim_count(&mut self, spm_name: &str) -> i32;
    fn spm_anim_finished(&mut self, spm_name: &str, anim_no: i32, elapsed_ms: i64) -> bool;
}

#[derive(Debug, Clone, Default)]
struct StackVal {
    int_val: i32,
    str_val: String,
    is_str: bool,
    is_relative: bool,
}

#[derive(Debug, Clone)]
struct CallFrame {
    script_name: String,
    user_func_id: Option<i32>,
    int_vars: Vec<i32>,
    str_vars: Vec<String>,
    pc: usize,
    bank_no: i32,
    /// True for CallScript and user_func calls (separate local variable scope);
    /// false for CallBank (shares cur_ints/cur_strs across banks of the same script).
    restore_vars: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigControlKind {
    Radio { group_val: i32 },
    Checkbox,
    Slider,
    TestButton { test_idx: usize },
    FontCycle { delta: i32 },
    FontColorDropdown,
    VoiceTab { tab_idx: usize },
    SystemVoice { voice_idx: usize },
    CharVoiceTest,
    CharVoiceToggle { enabled: bool },
    CharVoiceSlider,
    ButtonEx { sys_flg: i32, flg_val: i32 },
    Language { slt_type: i32, lang_id: i32 },
    StaticButton,
}

#[derive(Debug, Clone)]
pub struct ConfigControlItem {
    pub key: String,
    pub kind: ConfigControlKind,
    pub rx: f32,
    pub ry: f32,
    pub rw: f32,
    pub rh: f32,
    pub x: f32,
    pub y: f32,
    pub slider_w: f32,
    pub anim_on: i32,
    pub anim_off: i32,
    pub anim_cursor: i32,
    pub active: bool,
    pub slider_val: f32,
    pub help: String,
    pub use_slider_spm: bool,
}

pub fn zodiac_options(default_val: &str) -> [&'static str; 12] {
    if !default_val.is_ascii() && !default_val.is_empty() {
        [
            "おひつじ座",
            "おうし座",
            "ふたご座",
            "かに座",
            "しし座",
            "おとめ座",
            "てんびん座",
            "さそり座",
            "いて座",
            "やぎ座",
            "みずがめ座",
            "うお座",
        ]
    } else {
        [
            "Aries",
            "Taurus",
            "Gemini",
            "Cancer",
            "Leo",
            "Virgo",
            "Libra",
            "Scorpio",
            "Sagittarius",
            "Capricorn",
            "Aquarius",
            "Pisces",
        ]
    }
}

#[derive(Debug, Clone, Default)]
pub struct SelectButtonState {
    pub active: bool,
    pub name: String,
    pub callback_bank: i32,
    pub can_cancel: bool,
    pub hovered_obj: i32,
    pub time_limit_ms: f32,
    pub elapsed_ms: f32,
}

#[derive(Debug, Clone, Default)]
pub struct TouchHoldHudState {
    pub active: bool,
    pub origin_x: f32,
    pub origin_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    /// Selected 4-way Flick direction (`0=Up, 1=Down, 2=Left, 3=Right`), `None` inside center deadzone.
    pub selected_dir: Option<usize>,
}

pub struct NexasVm {
    pub vfs: Arc<NexasVfs>,
    pub db: Arc<GameDatabase>,
    pub mapper: FuncMapper,
    pub audio: Arc<Mutex<AudioMixer>>,
    pub videos: VideoManager,
    pub fullscreen_movie: FullscreenMovieState,
    pub saves: SaveManager,
    pub persistent: PersistentGlobalData,

    // Script storage & execution
    scripts: HashMap<String, Arc<NexasScript>>,
    pub cur_script_name: String,
    cur_user_func: Option<i32>,
    pub cur_bank: i32,
    pub pc: usize,
    cur_ints: Vec<i32>,
    cur_strs: Vec<String>,
    pub global_ints: Vec<i32>,
    pub global_strs: Vec<String>,
    pub flags: HashMap<i32, i32>,
    config_tables: HashMap<i32, DatTable>,
    call_stack: Vec<CallFrame>,
    eval_stack: Vec<StackVal>,
    param_stack: Vec<StackVal>,
    param_min_clamps: HashMap<usize, i32>,
    param_max_clamps: HashMap<usize, i32>,
    param_is_relative: HashMap<usize, bool>,

    // Accumulator registers
    val_int: i32,
    val_str: String,
    val_is_str: bool,
    tmp_int: i32,
    tmp_str: String,
    tmp_is_str: bool,

    // Runtime & scene state
    pub clock_ms: f64,
    pub cur_plane: i32,
    pub planes: BTreeMap<i32, PlaneState>,
    pub stands: BTreeMap<SceneKey, StandState>,
    pub objects: BTreeMap<SceneKey, SceneObject>,
    pub object_groups: BTreeMap<SceneKey, ObjectGroup>,
    pub effects: ScreenEffects,
    pub faded_out_black: bool,
    pub transition: ScreenTransition,
    pub message: MessageState,
    pub choices: Vec<ChoiceItem>,
    pub last_choice_rects: Vec<(f32, f32, f32, f32)>,
    pub waiting_choice: bool,
    pub hovered_choice: i32,
    pub select_btn: SelectButtonState,
    pub touch_hold_hud: TouchHoldHudState,
    pub overlay: OverlayState,
    pub backlog: Vec<BackLogEntry>,
    pub face_visible: bool,
    pub menu_enabled: bool,
    pub save_enabled: bool,
    pub save_disabled_msg: String,
    pub return_title_enabled: bool,
    pub cursor_visible: bool,
    pub fix_cursor_type: i32,
    pub input_enabled: bool,
    pub input_skip_bank: i32,
    pub info_message: String,
    pub info_message_kind: InfoMsgKind,
    pub info_message_timer_ms: f32,
    pub save_message_override: String,
    pub event_no: i32,
    pub effect_speed_enabled: bool,
    pub auto_mode: bool,
    pub auto_timer_ms: f32,
    pub skip_mode: bool,
    pub ctrl_held: bool,
    pub fast_forward_waits: bool,
    pub exit_requested: bool,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub mouse_moved: bool,
    pub mouse_left_down: bool,
    pub mouse_left_clicked: bool,
    pub control_bar_visible: bool,
    pub save_bar_visible: bool,
    pub save_bar_locked: bool,
    pub touch_bars_pinned: bool,
    pub save_bar_scroll: usize,
    pub hovered_help: Option<(String, (f32, f32, f32, f32))>,
    pub pending_save_slot: Option<usize>,
    pub pending_ui_language_reload: Option<i32>,
    pub player_names: [String; 3],
    pub player_name_changed: [bool; 3],
    pub pending_text_edit: Option<PendingTextEdit>,
    pub consta_enabled: bool,
    pub consta_session_posts: Vec<String>,
    pub consta_story_char_idx: i32,
    pub produce_enabled: bool,
    pub produce_id: i32,
    pub produce_hud: ProduceHudState,
    pub check_win_dont_ask: bool,
    pub cfg_voice_tab: usize,
    pub cfg_font_color_idx: usize,
    pub cfg_font_color_open: bool,
    pub cfg_selected_cmd: i32,
    pub extra_music_loop_mode: u8,
    pre_extra_bgm: Option<i32>,
    extra_bgm_changed: bool,
    call_objects: BTreeMap<i32, (String, i32)>,

    // Waits
    wait_timer_ms: f32,
    wait_click_only: bool,
    wait_no_skip: bool,
    wait_transition: bool,
    wait_screen_fx: bool,
    wait_visual_fx: bool,
    wait_shake: bool,
    wait_obj_id: i32,   // -2 = none, -1 = all, >=0 = specific obj
    wait_movie_obj_id: i32, // -2 = none, -1 = all, >=0 = specific movie obj
    wait_movie_can_skip: bool,
    wait_stand_pos: i32, // -2 = none, -1 = all, >=0 = specific slot
    wait_scroll: bool,
    wait_zoom: bool,
    wait_rotate: bool,
    wait_bgm: bool,
    wait_se: i32,       // -2 = none
    wait_se_can_skip: bool,
    wait_voice: bool,
    in_btn_callback: bool,
    cb_exited_select: bool,
    cb_return_val: i32,
    rng_state: u64,
}

impl NexasVm {
    pub fn new(
        vfs: Arc<NexasVfs>,
        db: Arc<GameDatabase>,
        audio: Arc<Mutex<AudioMixer>>,
        saves: SaveManager,
    ) -> Self {
        let mapper = FuncMapper::calibrate(&vfs, &db);
        log::info!(
            "NeXAS VM calibrated: {} | {} ({}x{})",
            mapper.profile_name,
            db.game_title,
            db.screen_width,
            db.screen_height
        );

        let mut persistent = saves.load_global();
        if persistent.config.window_alpha == 0 && db.ui.default_window_alpha > 0 {
            persistent.config.window_alpha = db.ui.default_window_alpha;
        }
        // Initialize player names from global save or game's playername.dat defaults
        let mut player_names = persistent.player_names.clone();
        let player_name_changed = persistent.player_name_changed;
        for i in 0..3 {
            if player_names[i].is_empty() && !db.ui.player_name.defaults[i].is_empty() {
                player_names[i] = db.ui.player_name.defaults[i].clone();
            }
        }
        // Seed buttonex default system flags if not already set in persistent global data
        for bx in &db.ui.button_ex {
            if bx.sys_flg >= 0 {
                persistent.system_flags.entry(bx.sys_flg).or_insert(bx.default_val);
            }
        }
        // Seed title-background override flag to -1 (default Opening Movie) when Title.bin
        // branches on GetSystemFlg(N) < 0 between SetMovieObject and SetVisualObject(N).
        Self::seed_title_movie_default_flags(&vfs, &db, &mapper, &mut persistent.system_flags);
        {
            if let Ok(mut m) = audio.lock() {
                m.master_vol = persistent.config.master_vol;
                m.bgm_vol = persistent.config.bgm_vol;
                m.se_vol = persistent.config.se_vol;
                m.voice_vol = persistent.config.voice_vol;
                m.sys_se_vol = persistent.config.sys_vol;
                m.sys_voice_vol = persistent.config.sys_vol;
            }
        }

        let mut planes = BTreeMap::new();
        planes.insert(0, PlaneState::default());
        let movie_cache_dir = std::env::var_os("NEXAS_CACHE_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("nexegs_movie_cache"));

        let mut effects = ScreenEffects::default();
        effects.zoom_cx = Tween::constant(db.screen_width as f32 * 0.5);
        effects.zoom_cy = Tween::constant(db.screen_height as f32 * 0.5);

        let mut vm = Self {
            vfs,
            db,
            mapper,
            audio,
            videos: VideoManager::new(movie_cache_dir),
            fullscreen_movie: FullscreenMovieState::default(),
            saves,
            persistent,
            scripts: HashMap::new(),
            cur_script_name: String::new(),
            cur_user_func: None,
            cur_bank: 0,
            pc: 0,
            cur_ints: Vec::new(),
            cur_strs: Vec::new(),
            global_ints: vec![0; 128],
            global_strs: vec![String::new(); 64],
            flags: HashMap::new(),
            config_tables: HashMap::new(),
            call_stack: Vec::new(),
            eval_stack: Vec::new(),
            param_stack: Vec::new(),
            param_min_clamps: HashMap::new(),
            param_max_clamps: HashMap::new(),
            param_is_relative: HashMap::new(),
            val_int: 0,
            val_str: String::new(),
            val_is_str: false,
            tmp_int: 0,
            tmp_str: String::new(),
            tmp_is_str: false,
            clock_ms: 0.0,
            cur_plane: 0,
            planes,
            stands: BTreeMap::new(),
            objects: BTreeMap::new(),
            object_groups: BTreeMap::new(),
            effects,
            faded_out_black: true,
            transition: ScreenTransition::default(),
            message: MessageState::default(),
            choices: Vec::new(),
            last_choice_rects: Vec::new(),
            waiting_choice: false,
            hovered_choice: -1,
            select_btn: SelectButtonState {
                hovered_obj: -1,
                ..Default::default()
            },
            touch_hold_hud: TouchHoldHudState::default(),
            overlay: OverlayState::None,
            backlog: Vec::new(),
            face_visible: true,
            menu_enabled: true,
            save_enabled: true,
            save_disabled_msg: String::new(),
            return_title_enabled: true,
            cursor_visible: true,
            fix_cursor_type: -999,
            input_enabled: true,
            input_skip_bank: -1,
            info_message: String::new(),
            info_message_kind: InfoMsgKind::Normal,
            info_message_timer_ms: 0.0,
            save_message_override: String::new(),
            event_no: -1,
            effect_speed_enabled: true,
            auto_mode: false,
            auto_timer_ms: 0.0,
            skip_mode: false,
            ctrl_held: false,
            fast_forward_waits: false,
            exit_requested: false,
            mouse_x: 960.0,
            mouse_y: 540.0,
            mouse_moved: false,
            mouse_left_down: false,
            mouse_left_clicked: false,
            control_bar_visible: false,
            save_bar_visible: false,
            save_bar_locked: false,
            touch_bars_pinned: false,
            save_bar_scroll: 0,
            hovered_help: None,
            pending_save_slot: None,
            pending_ui_language_reload: None,
            player_names,
            player_name_changed,
            pending_text_edit: None,
            consta_enabled: false,
            consta_session_posts: Vec::new(),
            consta_story_char_idx: -1,
            produce_enabled: false,
            produce_id: -1,
            produce_hud: ProduceHudState::default(),
            check_win_dont_ask: false,
            cfg_voice_tab: 0,
            cfg_font_color_idx: 0,
            cfg_font_color_open: false,
            cfg_selected_cmd: 0,
            extra_music_loop_mode: 1,
            pre_extra_bgm: None,
            extra_bgm_changed: false,
            call_objects: BTreeMap::new(),
            wait_timer_ms: 0.0,
            wait_click_only: false,
            wait_no_skip: false,
            wait_transition: false,
            wait_screen_fx: false,
            wait_visual_fx: false,
            wait_shake: false,
            wait_obj_id: -2,
            wait_movie_obj_id: -2,
            wait_movie_can_skip: false,
            wait_stand_pos: -2,
            wait_scroll: false,
            wait_zoom: false,
            wait_rotate: false,
            wait_bgm: false,
            wait_se: -2,
            wait_se_can_skip: false,
            wait_voice: false,
            in_btn_callback: false,
            cb_exited_select: false,
            cb_return_val: -1,
            rng_state: 0x4E58_4153_1234_5678,
        };
        vm.mouse_x = vm.db.screen_width as f32 * 0.5;
        vm.mouse_y = vm.db.screen_height as f32 * 0.5;
        vm.effects.zoom_cx = Tween::constant(vm.mouse_x);
        vm.effects.zoom_cy = Tween::constant(vm.mouse_y);
        vm.effects.fade_level = Tween::constant(100.0);
        vm.faded_out_black = true; // NeXAS starts dark until first FadeIn or SetVisual
        vm.init_globals();
        vm
    }

    fn init_globals(&mut self) {
        let Some(nb) = self.vfs.read_script("__global") else {
            return;
        };
        let is_u8 = to_lower_ascii(&nb.resolved_name).ends_with(".binu8");
        let Ok(gmod) = NexasScript::parse_global(&nb.data, is_u8, self.vfs.encoding()) else {
            return;
        };
        self.global_ints = vec![0; gmod.int_var_names.len().max(64) + 16];
        self.global_strs = vec![String::new(); gmod.str_var_names.len().max(64) + 16];
        if !gmod.init_code.is_empty() {
            let mut dummy_i = std::mem::take(&mut self.global_ints);
            let mut dummy_s = std::mem::take(&mut self.global_strs);
            self.run_init_code(&gmod, &mut dummy_i, &mut dummy_s);
            self.global_ints = dummy_i;
            self.global_strs = dummy_s;
        }
    }

    pub fn boot(&mut self) -> bool {
        let boot = if self.db.boot_script.is_empty() {
            "system".to_owned()
        } else {
            self.db.boot_script.clone()
        };
        let bank = self.db.boot_bank;
        self.load_script(&boot, bank, &[])
    }

    pub fn jump_to_script_pc(&mut self, script_name: &str, pc: usize) {
        if self.load_script(script_name, 0, &[]) {
            self.pc = pc;
            self.wait_timer_ms = 0.0;
            self.wait_transition = false;
            self.message.waiting_click = false;
        }
    }

    pub fn return_to_title(&mut self) -> bool {
        self.overlay = OverlayState::None;
        self.touch_hold_hud.active = false;
        self.auto_mode = false;
        self.skip_mode = false;
        self.consta_enabled = false;
        self.consta_session_posts.clear();
        self.pre_extra_bgm = None;
        self.extra_bgm_changed = false;
        self.audio_stop_voice();
        let target = if self.db.return_title_script.is_empty() {
            "title".to_owned()
        } else {
            self.db.return_title_script.clone()
        };
        let bank = self.db.return_title_bank;
        self.load_script(&target, bank, &[])
    }

    fn resolve_script(&mut self, name: &str) -> Option<Arc<NexasScript>> {
        let key = to_lower_ascii(strip_extension(strip_path(name)));
        if let Some(sc) = self.scripts.get(&key) {
            return Some(Arc::clone(sc));
        }
        let nb = self.vfs.read_script(name)?;
        let mut sc = NexasScript::parse(
            strip_extension(&nb.resolved_name),
            &nb.data,
            self.vfs.encoding(),
        )
        .ok()?;
        sc.normalize_legacy_opcodes(self.mapper.vm_opcode_count);
        let arc = Arc::new(sc);
        self.scripts.insert(key, Arc::clone(&arc));
        Some(arc)
    }

    fn current_module(&self) -> Option<&ScriptModule> {
        let key = to_lower_ascii(&self.cur_script_name);
        let sc = self.scripts.get(&key)?;
        match self.cur_user_func {
            Some(fid) => sc.user_funcs.get(&fid),
            None => Some(&sc.main),
        }
    }

    pub fn load_script(&mut self, name: &str, bank_no: i32, bank_args: &[i32]) -> bool {
        let Some(sc) = self.resolve_script(name) else {
            log::warn!("Script not found: {name}");
            return false;
        };
        self.call_stack.clear();
        self.eval_stack.clear();
        self.param_stack.clear();
        self.param_min_clamps.clear();
        self.param_max_clamps.clear();
        self.param_is_relative.clear();
        self.clear_waits();
        self.message.waiting_click = false;
        self.waiting_choice = false;
        self.choices.clear();
        self.select_btn = SelectButtonState {
            hovered_obj: -1,
            ..Default::default()
        };
        self.overlay = OverlayState::None;
        self.input_enabled = true;
        self.input_skip_bank = -1;

        self.cur_script_name = sc.name.clone();
        self.cur_user_func = None;
        self.cur_ints = vec![0; sc.main.int_var_names.len().max(16)];
        self.cur_strs = vec![String::new(); sc.main.str_var_names.len().max(16)];
        if !sc.main.init_code.is_empty() {
            let mut iv = std::mem::take(&mut self.cur_ints);
            let mut sv = std::mem::take(&mut self.cur_strs);
            self.run_init_code(&sc.main, &mut iv, &mut sv);
            self.cur_ints = iv;
            self.cur_strs = sv;
        }
        self.jump_to_bank(&sc.main, bank_no, bank_args);
        true
    }

    fn jump_to_bank(&mut self, mod_: &ScriptModule, bank_no: i32, bank_args: &[i32]) {
        self.cur_bank = bank_no;
        if let Some(bd) = mod_.banks.get(&bank_no) {
            for k in 0..8 {
                let slot = bd.param_var_slots[k];
                if slot >= 0 {
                    let mut val = bd.defaults[k];
                    if let Some(&arg) = bank_args.get(k) {
                        if arg != DEFAULT_ARG {
                            val = arg;
                        }
                    }
                    if val != DEFAULT_ARG {
                        self.set_int_var(slot, val);
                    }
                }
            }
            self.pc = bd.entry_pc.max(0) as usize;
        } else {
            self.pc = mod_.bank_entry_pc(bank_no).unwrap_or(0);
        }
    }

    fn clear_waits(&mut self) {
        self.wait_timer_ms = 0.0;
        self.wait_click_only = false;
        self.wait_no_skip = false;
        self.wait_transition = false;
        self.wait_screen_fx = false;
        self.wait_visual_fx = false;
        self.wait_shake = false;
        self.wait_obj_id = -2;
        self.wait_movie_obj_id = -2;
        self.wait_movie_can_skip = false;
        self.wait_stand_pos = -2;
        self.wait_scroll = false;
        self.wait_zoom = false;
        self.wait_rotate = false;
        self.wait_bgm = false;
        self.wait_se = -2;
        self.wait_se_can_skip = false;
        self.wait_voice = false;
    }

    pub fn is_blocked_on_user(&self) -> bool {
        self.message.waiting_click
            || self.wait_click_only
            || self.waiting_choice
            || self.select_btn.active
            || self.overlay != OverlayState::None
            || self.fullscreen_movie.active
    }

    fn is_waiting_timer(&self) -> bool {
        self.wait_timer_ms > 0.0
            || self.wait_transition
            || self.wait_screen_fx
            || self.wait_visual_fx
            || self.wait_shake
            || self.wait_obj_id != -2
            || self.wait_movie_obj_id != -2
            || self.wait_stand_pos != -2
            || self.wait_scroll
            || self.wait_zoom
            || self.wait_rotate
            || self.wait_bgm
            || self.wait_se != -2
            || self.wait_voice
    }

    pub fn step(&mut self, dt_ms: f32, metrics: &mut dyn AssetMetrics) {
        if self.exit_requested || self.cur_script_name.is_empty() {
            return;
        }
        let dt = dt_ms.clamp(0.0, 200.0);
        self.clock_ms += dt as f64;
        self.mouse_left_clicked = false;

        self.tick_animations(dt, metrics);

        // If user is in a native overlay menu, pause script execution (BG movies already ticked)
        if self.overlay != OverlayState::None {
            return;
        }

        // Check fullscreen PlayMovie completion or fast-forward skip
        if self.fullscreen_movie.active {
            let ff_skip = self.fast_forward_waits
                || ((self.skip_mode || self.ctrl_held) && self.fullscreen_movie.can_skip);
            if ff_skip || self.videos.is_finished(FULLSCREEN_MOVIE_ID) {
                self.videos.stop_fullscreen();
                self.fullscreen_movie.active = false;
            } else {
                return;
            }
        }

        // Update SelectButton time limit if active
        if self.select_btn.active && self.select_btn.time_limit_ms > 0.0 {
            self.select_btn.elapsed_ms += dt;
            if self.select_btn.elapsed_ms >= self.select_btn.time_limit_ms {
                self.dispatch_select_button_event(SELECTBUTTON_TIMELIMIT, -1, metrics);
            }
        }

        // Advance text reveal, inline @w/@t/@k/@p/@h/@v/@d/@e/@a/@m tokens, Auto mode, and Skip mode
        if self.message.waiting_click {
            let speed = self
                .message
                .parsed
                .text_speed_override
                .unwrap_or(self.persistent.config.text_speed);
            let total = self.message.parsed.total_chars as f32;
            let already_fast = self.message.is_already_read
                && self.config_opt("msg_chk_21", 0) != 0;
            if self.skip_mode
                || self.ctrl_held
                || speed >= 32
                || already_fast
                || self.message.instant_reveal_active
            {
                self.message.revealed_chars = total;
                self.message.pause_timer_ms = 0.0;
                self.message.mid_wait_click = false;
                self.message.mid_wait_is_page = false;
                self.process_message_inline_events(true);
            } else if self.message.mid_wait_click {
                // Waiting for user click on @k or @p mid-line pause
            } else if self.message.pause_timer_ms > 0.0 {
                self.message.pause_timer_ms = (self.message.pause_timer_ms - dt).max(0.0);
                if self.message.pause_timer_ms <= 0.0 {
                    self.process_message_inline_events(false);
                }
            } else {
                let prev_floor = self.message.revealed_chars.floor() as usize;
                let chars_per_sec = 18.0 + (speed as f32) * 3.5;
                self.message.revealed_chars =
                    (self.message.revealed_chars + chars_per_sec * dt / 1000.0).min(total);
                let new_floor = self.message.revealed_chars.floor() as usize;
                // Punctuation micro-wait when Config msg_punct_0 is ON
                if new_floor > prev_floor && self.config_opt("msg_punct_0", 1) != 0 {
                    if let Some(ch) = self.message.parsed.text.chars().nth(new_floor.saturating_sub(1)) {
                        if matches!(ch, '。' | '！' | '？' | '…' | '.' | '!' | '?') {
                            self.message.pause_timer_ms = self.message.pause_timer_ms.max(120.0);
                        } else if matches!(ch, '、' | ',') {
                            self.message.pause_timer_ms = self.message.pause_timer_ms.max(60.0);
                        }
                    }
                }
                self.process_message_inline_events(false);
            }
            self.message.wait_icon_timer_ms += dt;

            let can_skip = self.persistent.config.skip_all_text || self.message.is_already_read;
            if (self.skip_mode || self.ctrl_held) && can_skip {
                self.message.waiting_click = false;
                self.message.windowless_active = false;
            } else if !self.message.mid_wait_click
                && self.message.pause_timer_ms <= 0.0
                && self.message.revealed_chars >= total
            {
                let voice_busy = self
                    .audio
                    .lock()
                    .map(|a| a.is_voice_playing())
                    .unwrap_or(false);
                if self.message.parsed.auto_advance_on_end {
                    // `@e`: advance immediately once text reveal & active voice complete
                    if !voice_busy || self.fast_forward_waits {
                        self.auto_timer_ms = 0.0;
                        self.message.waiting_click = false;
                        self.message.windowless_active = false;
                    }
                } else if self.auto_mode || self.message.parsed.auto_advance_auto {
                    if !voice_busy {
                        let delay_ms = 400.0 + (32 - self.persistent.config.auto_speed).max(0) as f32 * 90.0;
                        self.auto_timer_ms += dt;
                        if self.auto_timer_ms >= delay_ms {
                            self.auto_timer_ms = 0.0;
                            self.message.waiting_click = false;
                            self.message.windowless_active = false;
                        }
                    }
                }
            }
        }

        let ff = self.fast_forward_waits || self.skip_mode || self.ctrl_held;

        if self.wait_timer_ms > 0.0 {
            self.wait_timer_ms = if ff {
                0.0
            } else {
                (self.wait_timer_ms - dt).max(0.0)
            };
        }
        if self.wait_transition {
            if ff || !self.transition.is_active() {
                self.finish_transition();
                self.wait_transition = false;
            }
        }
        if self.wait_screen_fx {
            let active = self.effects.fade_level.is_active()
                || self.effects.flash_level.is_active()
                || self.effects.sepia.is_active();
            if ff || !active {
                if ff {
                    self.effects.fade_level.finish();
                    self.effects.flash_level.finish();
                    self.effects.sepia.finish();
                }
                self.wait_screen_fx = false;
            }
        }
        if self.wait_visual_fx {
            let active = self.planes.values().any(|p| {
                p.move_x.is_active()
                    || p.move_y.is_active()
                    || p.plane_x.is_active()
                    || p.plane_y.is_active()
                    || p.zoom_x.is_active()
                    || p.zoom_y.is_active()
                    || p.fade_param.is_active()
            });
            if ff || !active {
                if ff {
                    for p in self.planes.values_mut() {
                        p.move_x.finish();
                        p.move_y.finish();
                        p.plane_x.finish();
                        p.plane_y.finish();
                        p.zoom_x.finish();
                        p.zoom_y.finish();
                        p.fade_param.finish();
                    }
                }
                self.wait_visual_fx = false;
            }
        }
        if self.wait_shake {
            if ff || !self.effects.shake.active {
                self.effects.shake.stop();
                self.wait_shake = false;
            }
        }
        if self.wait_obj_id != -2 {
            if ff || !self.is_object_animating(self.cur_plane, self.wait_obj_id) {
                if ff {
                    self.finish_object_anims(self.cur_plane, self.wait_obj_id);
                }
                self.wait_obj_id = -2;
            }
        }
        if self.wait_movie_obj_id != -2 {
            let movie_done = if self.wait_movie_obj_id < 0 {
                self.objects.values().all(|o| {
                    !matches!(o.kind, ObjectKind::Movie { looping: false, .. })
                        || self.videos.is_finished(video_key(o.plane_id, o.id))
                })
            } else {
                self.videos.is_finished(self.wait_movie_obj_id)
            };
            if ff || movie_done {
                self.wait_movie_obj_id = -2;
                self.wait_movie_can_skip = false;
            }
        }
        if self.wait_stand_pos != -2 {
            if ff || !self.is_stand_animating(self.cur_plane, self.wait_stand_pos) {
                if ff {
                    self.finish_stand_anims(self.cur_plane, self.wait_stand_pos);
                }
                self.wait_stand_pos = -2;
            }
        }
        if self.wait_scroll {
            let scrolling = self
                .planes
                .values()
                .any(|p| p.scroll_x.is_active() || p.scroll_y.is_active());
            if ff || !scrolling {
                if ff {
                    for p in self.planes.values_mut() {
                        p.scroll_x.finish();
                        p.scroll_y.finish();
                    }
                }
                self.wait_scroll = false;
            }
        }
        if self.wait_zoom {
            if ff
                || (!self.effects.zoom_x.is_active()
                    && !self.effects.zoom_y.is_active()
                    && !self.effects.zoom_cx.is_active()
                    && !self.effects.zoom_cy.is_active())
            {
                if ff {
                    self.effects.zoom_x.finish();
                    self.effects.zoom_y.finish();
                    self.effects.zoom_cx.finish();
                    self.effects.zoom_cy.finish();
                }
                self.wait_zoom = false;
            }
        }
        if self.wait_rotate {
            if ff || !self.effects.rotate.is_active() {
                if ff {
                    self.effects.rotate.finish();
                }
                self.wait_rotate = false;
            }
        }
        if self.wait_bgm {
            let fading = self.audio.lock().map(|a| a.is_bgm_fading()).unwrap_or(false);
            if ff || !fading {
                self.wait_bgm = false;
            }
        }
        if self.wait_se != -2 {
            let busy = self
                .audio
                .lock()
                .map(|a| a.is_se_playing(self.wait_se))
                .unwrap_or(false);
            // Don't let lingering skip_mode kill a foreground movie WaitSE on frame 0;
            // explicit click/cancel or fast_forward_waits still skips cleanly.
            let allow_ff = self.fast_forward_waits
                || ((self.skip_mode || self.ctrl_held) && !self.has_foreground_movie_object());
            if allow_ff || !busy {
                self.wait_se = -2;
                self.wait_se_can_skip = false;
            }
        }
        if self.wait_voice {
            let busy = self
                .audio
                .lock()
                .map(|a| a.is_voice_playing())
                .unwrap_or(false);
            if ff || !busy {
                self.wait_voice = false;
            }
        }

        if self.is_waiting_timer() || self.is_blocked_on_user() {
            return;
        }

        // Execute bytecode until next wait, message, choice, select_button, or frame budget
        let mut guard = 0usize;
        while guard < 120_000
            && !self.exit_requested
            && !self.is_waiting_timer()
            && !self.is_blocked_on_user()
        {
            guard += 1;
            let (op, arg) = {
                let Some(mod_) = self.current_module() else {
                    break;
                };
                if self.pc * 2 + 1 >= mod_.code.len() {
                    if !self.return_from_frame(false) {
                        break;
                    }
                    continue;
                }
                let o = mod_.code[self.pc * 2];
                let a = mod_.code[self.pc * 2 + 1];
                self.pc += 1;
                (o, a)
            };
            self.execute_op(op, arg, false, metrics);
        }
    }

    fn tick_animations(&mut self, dt: f32, metrics: &mut dyn AssetMetrics) {
        if self.info_message_timer_ms > 0.0 {
            self.info_message_timer_ms = (self.info_message_timer_ms - dt).max(0.0);
            if self.info_message_timer_ms == 0.0 {
                self.info_message.clear();
            }
        }

        if self.transition.is_active() && !self.transition.need_capture_prev {
            self.transition.elapsed_ms += dt;
            if self.transition.elapsed_ms >= self.transition.duration_ms {
                self.finish_transition();
            }
        }

        self.effects.fade_level.tick(dt);
        self.effects.flash_level.tick(dt);
        self.effects.sepia.tick(dt);
        self.effects.zoom_x.tick(dt);
        self.effects.zoom_y.tick(dt);
        self.effects.zoom_cx.tick(dt);
        self.effects.zoom_cy.tick(dt);
        self.effects.rotate.tick(dt);
        self.effects.mosaic.tick(dt);
        self.effects.pinboke.tick(dt);
        self.effects.shake.tick(dt);

        for plane in self.planes.values_mut() {
            plane.move_x.tick(dt);
            plane.move_y.tick(dt);
            plane.plane_x.tick(dt);
            plane.plane_y.tick(dt);
            plane.scroll_x.tick(dt);
            plane.scroll_y.tick(dt);
            plane.zoom_x.tick(dt);
            plane.zoom_y.tick(dt);
            plane.fade_param.tick(dt);
        }

        let mut del_stands = Vec::new();
        for (&slot, st) in &mut self.stands {
            st.elapsed_ms += dt;
            st.move_x.tick(dt);
            st.move_y.tick(dt);
            st.add_x.tick(dt);
            st.add_y.tick(dt);
            st.zoom_x.tick(dt);
            st.zoom_y.tick(dt);
            st.rotate.tick(dt);
            if st.rotate_speed != 0.0 {
                let dr = st.rotate_speed * (dt / 1000.0);
                st.rotate.start += dr;
                st.rotate.end += dr;
            }
            st.zoom_cycle_x.tick(dt);
            st.zoom_cycle_y.tick(dt);
            st.rot_cycle.tick(dt);
            st.turn_x.tick(dt);
            st.turn_y.tick(dt);
            st.raster_x.tick(dt);
            st.raster_y.tick(dt);
            st.fade_param.tick(dt);
            st.blink.tick(dt);
            st.shake.tick(dt);
            if st.delete_on_fade_end && !st.fade_param.is_active() {
                del_stands.push(slot);
            }
        }
        for s in del_stands {
            self.stands.remove(&s);
        }

        // Tick AsyncStand task lists
        let mut async_del_stands = Vec::new();
        for (&slot, st) in &mut self.stands {
            let track_ids: Vec<i32> = st.async_tasks.keys().copied().collect();
            let mut should_del = false;
            for tid in track_ids {
                let mut steps_ran = 0usize;
                loop {
                    if steps_ran >= 16 {
                        break;
                    }
                    let Some(track) = st.async_tasks.get_mut(&tid) else {
                        break;
                    };
                    if !track.running || track.finished {
                        break;
                    }
                    if track.timer_ms > 0.0 {
                        track.timer_ms = (track.timer_ms - dt).max(0.0);
                        if track.timer_ms > 0.0 {
                            break;
                        }
                    }
                    if track.pc >= track.steps.len() {
                        track.running = false;
                        track.finished = true;
                        break;
                    }
                    let step = track.steps[track.pc].clone();
                    track.pc += 1;
                    steps_ran += 1;
                    match step {
                        AsyncTaskStep::Move { time, x, rel_x, y, rel_y } => {
                            if x != NOCHANGEVALUE {
                                let tx = if rel_x { st.move_x.value() + x as f32 } else { x as f32 };
                                st.move_x.start_to(tx, time);
                            }
                            if y != NOCHANGEVALUE {
                                let ty = if rel_y { st.move_y.value() + y as f32 } else { y as f32 };
                                st.move_y.start_to(ty, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::MoveAdd { time, dx, dy } => {
                            if dx != NOCHANGEVALUE { st.add_x.start_to(dx as f32, time); }
                            if dy != NOCHANGEVALUE { st.add_y.start_to(dy as f32, time); }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Zoom { time, zx, rel_zx, zy, rel_zy } => {
                            if zx != NOCHANGEVALUE {
                                let tz = if rel_zx { st.zoom_x.value() + zx as f32 } else { zx as f32 };
                                st.zoom_x.start_to(tz, time);
                            }
                            if zy != NOCHANGEVALUE {
                                let tz = if rel_zy { st.zoom_y.value() + zy as f32 } else { zy as f32 };
                                st.zoom_y.start_to(tz, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Rotate { time, angle } => {
                            if angle != NOCHANGEVALUE { st.rotate.start_to(angle as f32, time); }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Turn { time, rx, ry } => {
                            if rx != NOCHANGEVALUE { st.turn_x.start_to(rx as f32, time); }
                            if ry != NOCHANGEVALUE { st.turn_y.start_to(ry as f32, time); }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Shake { time, mode, amp, period } => {
                            st.shake.start(time, mode, amp, period);
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Fade { time, ftype, rel_ft, fval, rel_fv } => {
                            if ftype != NOCHANGEVALUE {
                                st.fade_type = if rel_ft { st.fade_type + ftype } else { ftype };
                            }
                            if fval != NOCHANGEVALUE {
                                let tv = if rel_fv { st.fade_param.value() + fval as f32 } else { fval as f32 };
                                st.fade_param.start_to(tv, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Sleep { time } => {
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::SleepRandom { min_time, max_time } => {
                            let lo = min_time.min(max_time).max(0) as u64;
                            let hi = min_time.max(max_time).max(0) as u64;
                            let span = (hi - lo + 1).max(1);
                            let picked = lo + (Self::next_rand_u64(&mut self.rng_state) % span);
                            let dur = (picked as f32) * 10.0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Jump { target_idx, max_loops } => {
                            let jump_pc = track.pc - 1;
                            let count = track.jump_counts.entry(jump_pc).or_insert(0);
                            if max_loops < 0 || *count < max_loops {
                                *count += 1;
                                track.pc = target_idx.min(track.steps.len());
                            }
                        }
                        AsyncTaskStep::Stop => {
                            track.running = false;
                            track.finished = true;
                            break;
                        }
                        AsyncTaskStep::Delete => {
                            track.running = false;
                            track.finished = true;
                            should_del = true;
                            break;
                        }
                        AsyncTaskStep::Hide { .. }
                        | AsyncTaskStep::Anime { .. }
                        | AsyncTaskStep::SEPlay { .. } => {}
                    }
                }
            }
            if should_del {
                async_del_stands.push(slot);
            }
        }
        for s in async_del_stands {
            self.stands.remove(&s);
        }

        let mut del_objs = Vec::new();
        for (&id, obj) in &mut self.objects {
            obj.x.tick(dt);
            obj.y.tick(dt);
            obj.add_x.tick(dt);
            obj.add_y.tick(dt);
            if obj.vel_x != 0.0 || obj.vel_y != 0.0 {
                let step_dt = if let Some(rem) = obj.vel_timer_ms {
                    dt.min(rem.max(0.0))
                } else {
                    dt
                };
                let s = step_dt / 16.6667;
                obj.x.start += obj.vel_x * s;
                obj.x.end += obj.vel_x * s;
                obj.y.start += obj.vel_y * s;
                obj.y.end += obj.vel_y * s;
                if let Some(ref mut rem) = obj.vel_timer_ms {
                    *rem -= dt;
                    if *rem <= 0.0 {
                        obj.vel_timer_ms = None;
                        obj.vel_x = 0.0;
                        obj.vel_y = 0.0;
                    }
                }
            }
            obj.zoom_x.tick(dt);
            obj.zoom_y.tick(dt);
            obj.rotate.tick(dt);
            if obj.rotate_speed != 0.0 {
                let dr = obj.rotate_speed * (dt / 1000.0);
                obj.rotate.start += dr;
                obj.rotate.end += dr;
            }
            obj.zoom_cycle_x.tick(dt);
            obj.zoom_cycle_y.tick(dt);
            obj.rot_cycle.tick(dt);
            obj.turn_x.tick(dt);
            obj.turn_y.tick(dt);
            obj.raster_x.tick(dt);
            obj.raster_y.tick(dt);
            obj.fade_param.tick(dt);
            obj.blink.tick(dt);
            obj.shake.tick(dt);
            if let ObjectKind::Anime {
                spm,
                anim_no,
                elapsed_ms,
                looping,
                paused,
                ..
            } = &mut obj.kind
            {
                if !*paused {
                    *elapsed_ms += dt;
                    if !*looping
                        && (obj.attr & OBJATTR_ANIMEENDDELETE) != 0
                        && metrics.spm_anim_finished(spm, *anim_no, *elapsed_ms as i64)
                    {
                        del_objs.push((id, video_key(obj.plane_id, obj.id)));
                    }
                }
            }
        }
        for (key, vk) in del_objs {
            self.videos.stop(vk);
            self.objects.remove(&key);
        }

        // Tick AsyncObject task lists (e.g. Seifuku2 focus button zoom pulse loops)
        let mut async_del_objs = Vec::new();
        let mut async_se_files: Vec<String> = Vec::new();
        for (&id, obj) in &mut self.objects {
            let track_ids: Vec<i32> = obj.async_tasks.keys().copied().collect();
            let mut should_del = false;
            for tid in track_ids {
                let mut steps_ran = 0usize;
                loop {
                    if steps_ran >= 16 {
                        break;
                    }
                    let Some(track) = obj.async_tasks.get_mut(&tid) else {
                        break;
                    };
                    if !track.running || track.finished {
                        break;
                    }
                    if track.timer_ms > 0.0 {
                        track.timer_ms = (track.timer_ms - dt).max(0.0);
                        if track.timer_ms > 0.0 {
                            break;
                        }
                    }
                    if track.pc >= track.steps.len() {
                        track.running = false;
                        track.finished = true;
                        break;
                    }
                    let step = track.steps[track.pc].clone();
                    track.pc += 1;
                    steps_ran += 1;
                    match step {
                        AsyncTaskStep::Move { time, x, rel_x, y, rel_y } => {
                            if x != NOCHANGEVALUE {
                                let tx = if rel_x { obj.x.value() + x as f32 } else { x as f32 };
                                obj.x.start_to(tx, time);
                            }
                            if y != NOCHANGEVALUE {
                                let ty = if rel_y { obj.y.value() + y as f32 } else { y as f32 };
                                obj.y.start_to(ty, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::MoveAdd { time, dx, dy } => {
                            if dx != NOCHANGEVALUE { obj.add_x.start_to(dx as f32, time); }
                            if dy != NOCHANGEVALUE { obj.add_y.start_to(dy as f32, time); }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Zoom { time, zx, rel_zx, zy, rel_zy } => {
                            if zx != NOCHANGEVALUE {
                                obj.zoom_cycle_x.stop();
                                let tz = if rel_zx { obj.zoom_x.value() + zx as f32 } else { zx as f32 };
                                obj.zoom_x.start_to(tz, time);
                            }
                            if zy != NOCHANGEVALUE {
                                obj.zoom_cycle_y.stop();
                                let tz = if rel_zy { obj.zoom_y.value() + zy as f32 } else { zy as f32 };
                                obj.zoom_y.start_to(tz, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Rotate { time, angle } => {
                            if angle != NOCHANGEVALUE {
                                obj.rot_cycle.stop();
                                obj.rotate_speed = 0.0;
                                obj.rotate.start_to(angle as f32, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Turn { time, rx, ry } => {
                            if rx != NOCHANGEVALUE { obj.turn_x.start_to(rx as f32, time); }
                            if ry != NOCHANGEVALUE { obj.turn_y.start_to(ry as f32, time); }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Shake { time, mode, amp, period } => {
                            obj.shake.start(time, mode, amp, period);
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Fade { time, ftype, rel_ft, fval, rel_fv } => {
                            if ftype != NOCHANGEVALUE {
                                obj.fade_type = if rel_ft { obj.fade_type + ftype } else { ftype };
                            }
                            if fval != NOCHANGEVALUE {
                                let tv = if rel_fv { obj.fade_param.value() + fval as f32 } else { fval as f32 };
                                obj.fade_param.start_to(tv, time);
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Hide { hidden } => {
                            obj.hidden = hidden;
                        }
                        AsyncTaskStep::Anime { time, anim_no, pat_no } => {
                            if let ObjectKind::Anime {
                                anim_no: ref mut a,
                                pat_override: ref mut p,
                                elapsed_ms: ref mut e,
                                ..
                            } = obj.kind
                            {
                                if anim_no >= 0 { *a = anim_no; *e = 0.0; }
                                *p = pat_no;
                            }
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::SEPlay { file, wait_time } => {
                            if !file.is_empty() {
                                async_se_files.push(file);
                            }
                            if wait_time > 0 {
                                let dur = decode_nexas_time(wait_time).0;
                                if dur > 0.0 {
                                    track.timer_ms = dur;
                                    break;
                                }
                            }
                        }
                        AsyncTaskStep::Sleep { time } => {
                            let dur = decode_nexas_time(time).0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::SleepRandom { min_time, max_time } => {
                            let lo = min_time.min(max_time).max(0) as u64;
                            let hi = min_time.max(max_time).max(0) as u64;
                            let span = (hi - lo + 1).max(1);
                            let picked = lo + (Self::next_rand_u64(&mut self.rng_state) % span);
                            let dur = (picked as f32) * 10.0;
                            if dur > 0.0 {
                                track.timer_ms = dur;
                                break;
                            }
                        }
                        AsyncTaskStep::Jump { target_idx, max_loops } => {
                            let jump_pc = track.pc - 1;
                            let count = track.jump_counts.entry(jump_pc).or_insert(0);
                            if max_loops < 0 || *count < max_loops {
                                *count += 1;
                                track.pc = target_idx.min(track.steps.len());
                            }
                        }
                        AsyncTaskStep::Stop => {
                            track.running = false;
                            track.finished = true;
                            break;
                        }
                        AsyncTaskStep::Delete => {
                            track.running = false;
                            track.finished = true;
                            should_del = true;
                            break;
                        }
                    }
                }
            }
            if should_del {
                async_del_objs.push((id, video_key(obj.plane_id, obj.id)));
            }
        }
        for (key, vk) in async_del_objs {
            self.videos.stop(vk);
            self.objects.remove(&key);
        }
        for se_file in async_se_files {
            if let Some(dec) = self.load_decoded_audio(&se_file) {
                if let Ok(mut a) = self.audio.lock() {
                    a.play_se_oneshot(dec, 100, 0, 100);
                }
            }
        }

        // Tick all active video decoders (respecting OBJATTR_BG_MOVIE when overlay menu is open)
        let mut bg_movie_ids = HashSet::new();
        let mut user_paused_ids = HashSet::new();
        let mut del_finished_movies = Vec::new();
        for (&key, obj) in &self.objects {
            if let ObjectKind::Movie {
                looping, paused, ..
            } = &obj.kind
            {
                let vk = video_key(obj.plane_id, obj.id);
                if (obj.attr & OBJATTR_BG_MOVIE) != 0 {
                    bg_movie_ids.insert(vk);
                }
                if *paused {
                    user_paused_ids.insert(vk);
                }
                if !*looping
                    && (obj.attr & OBJATTR_ANIMEENDDELETE) != 0
                    && self.videos.is_finished(vk)
                {
                    del_finished_movies.push((key, vk));
                }
            }
        }
        self.videos.tick(
            dt,
            self.overlay != OverlayState::None,
            &bg_movie_ids,
            &user_paused_ids,
        );
        for (key, vk) in del_finished_movies {
            self.videos.stop(vk);
            self.objects.remove(&key);
        }

        // Tick particle object groups (SetObjectGroup: Sakura.spm, rain, snow, etc.)
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        for grp in self.object_groups.values_mut() {
            grp.fade_param.tick(dt);
            grp.spawn_timer_ms -= dt;
            if grp.spawn_timer_ms <= 0.0 && grp.particles.len() < grp.max_count {
                let r1 = Self::next_rand_f32(&mut self.rng_state);
                let r2 = Self::next_rand_f32(&mut self.rng_state);
                let r3 = Self::next_rand_f32(&mut self.rng_state);
                let r4 = Self::next_rand_f32(&mut self.rng_state);
                let r5 = Self::next_rand_f32(&mut self.rng_state);
                let r6 = Self::next_rand_f32(&mut self.rng_state);
                let px = grp.min_x + (grp.max_x - grp.min_x) * r1;
                let py = grp.min_y + (grp.max_y - grp.min_y) * r2;
                let (vx, vy) = if grp.use_vector {
                    let spd = grp.speed_min + (grp.speed_max - grp.speed_min) * r3;
                    let deg = grp.angle_min + (grp.angle_max - grp.angle_min) * r4;
                    let rad = deg.to_radians();
                    (rad.cos() * spd, rad.sin() * spd)
                } else {
                    (
                        grp.vx_min + (grp.vx_max - grp.vx_min) * r3,
                        grp.vy_min + (grp.vy_max - grp.vy_min) * r4,
                    )
                };
                let zoom = grp.zoom_min + (grp.zoom_max - grp.zoom_min) * r5;
                let zoom_y = if grp.zoom_y_locked {
                    zoom
                } else {
                    grp.zoom_y_min + (grp.zoom_y_max - grp.zoom_y_min) * r6
                };
                let rot = if grp.rotate_link && (vx.abs() > 0.001 || vy.abs() > 0.001) {
                    vy.atan2(vx).to_degrees()
                } else {
                    grp.rot_min + (grp.rot_max - grp.rot_min) * r6
                };
                let rs = grp.rot_speed_min + (grp.rot_speed_max - grp.rot_speed_min) * r1;
                let a_lo = grp.anim_min.min(grp.anim_max);
                let a_hi = grp.anim_min.max(grp.anim_max);
                let span = (a_hi - a_lo + 1).max(1) as u64;
                let anim_no = a_lo + (Self::next_rand_u64(&mut self.rng_state) % span) as i32;
                grp.particles.push(ParticleItem {
                    x: px,
                    y: py,
                    vx,
                    vy,
                    rot,
                    rot_speed: rs,
                    zoom,
                    zoom_y,
                    alpha: 1.0,
                    anim_no,
                    elapsed_ms: r2 * 400.0,
                    shake_phase: r5 * std::f32::consts::TAU,
                });
                let iv = grp.min_interval_ms
                    + (grp.max_interval_ms - grp.min_interval_ms) * r3;
                grp.spawn_timer_ms = iv.max(16.0);
            }
            let sec = dt / 1000.0;
            for p in &mut grp.particles {
                p.x += p.vx * sec * 60.0;
                p.y += p.vy * sec * 60.0;
                if grp.shake_amp > 0.0 && grp.shake_cycle_ms > 0.0 {
                    p.shake_phase += (dt / grp.shake_cycle_ms) * std::f32::consts::TAU;
                    p.x += p.shake_phase.sin() * grp.shake_amp * sec;
                }
                p.rot += p.rot_speed * sec;
                p.elapsed_ms += dt;
            }
            let (cl, ct, cr, cb) = if grp.has_clip {
                (
                    grp.clip_rect[0] - 180.0,
                    grp.clip_rect[1] - 180.0,
                    grp.clip_rect[2] + 180.0,
                    grp.clip_rect[3] + 180.0,
                )
            } else {
                (-300.0, -300.0, sw + 300.0, sh + 300.0)
            };
            grp.particles.retain(|p| p.x >= cl && p.x <= cr && p.y >= ct && p.y <= cb);
        }
    }

    fn finish_transition(&mut self) {
        match self.transition.kind {
            TransitionKind::FadeOut
            | TransitionKind::RuleFadeOut
            | TransitionKind::CurtainFadeOut
            | TransitionKind::SideCurtainFadeOut
            | TransitionKind::ZoomFadeOut
            | TransitionKind::MosaicFadeOut
            | TransitionKind::ScrollFadeOut
            | TransitionKind::ScrollOut
            | TransitionKind::WaveFadeOut
            | TransitionKind::RotateFadeOut
            | TransitionKind::TurnFadeOut => {
                self.faded_out_black = true;
            }
            TransitionKind::FlashOut
            | TransitionKind::RuleFlashOut
            | TransitionKind::AddOut
            | TransitionKind::ZoomFlashOut
            | TransitionKind::ZoomAddOut
            | TransitionKind::MosaicFlashOut
            | TransitionKind::MosaicAddOut
            | TransitionKind::ScrollFlashOut
            | TransitionKind::ScrollAddOut
            | TransitionKind::WaveFlashOut
            | TransitionKind::RotateFlashOut
            | TransitionKind::RotateAddOut
            | TransitionKind::TurnFlashOut => {
                self.faded_out_black = false;
                self.effects.flash_level = Tween::constant(100.0);
                self.effects.flash_r = 255;
                self.effects.flash_g = 255;
                self.effects.flash_b = 255;
            }
            TransitionKind::None => {}
            _ => {
                self.faded_out_black = false;
                self.effects.fade_level = Tween::constant(100.0);
                self.effects.fade_r = 255;
                self.effects.fade_g = 255;
                self.effects.fade_b = 255;
                self.effects.flash_level = Tween::constant(0.0);
                self.effects.flash_r = 255;
                self.effects.flash_g = 255;
                self.effects.flash_b = 255;
            }
        }
        self.transition = ScreenTransition::default();
    }

    fn is_object_animating(&self, plane_id: i32, id: i32) -> bool {
        let check = |o: &SceneObject| {
            o.x.is_active()
                || o.y.is_active()
                || o.add_x.is_active()
                || o.add_y.is_active()
                || o.vel_timer_ms.is_some()
                || o.zoom_x.is_active()
                || o.zoom_y.is_active()
                || o.rotate.is_active()
                || o.fade_param.is_active()
                || o.shake.active
        };
        if id < 0 {
            self.objects
                .values()
                .filter(|o| plane_id < 0 || o.plane_id == plane_id)
                .any(check)
        } else {
            self.objects.get(&pk(plane_id, id)).is_some_and(check)
        }
    }

    fn finish_object_anims(&mut self, plane_id: i32, id: i32) {
        let finish_one = |o: &mut SceneObject| {
            o.x.finish();
            o.y.finish();
            o.add_x.finish();
            o.add_y.finish();
            if let Some(rem) = o.vel_timer_ms.take() {
                let s = rem.max(0.0) / 16.6667;
                o.x.start += o.vel_x * s;
                o.x.end += o.vel_x * s;
                o.y.start += o.vel_y * s;
                o.y.end += o.vel_y * s;
                o.vel_x = 0.0;
                o.vel_y = 0.0;
            }
            o.zoom_x.finish();
            o.zoom_y.finish();
            o.rotate.finish();
            o.turn_x.finish();
            o.turn_y.finish();
            o.fade_param.finish();
            o.shake.stop();
        };
        if id < 0 {
            for o in self.objects.values_mut() {
                if plane_id < 0 || o.plane_id == plane_id {
                    finish_one(o);
                }
            }
        } else if let Some(o) = self.objects.get_mut(&pk(plane_id, id)) {
            finish_one(o);
        }
    }

    fn is_stand_animating(&self, plane_id: i32, pos: i32) -> bool {
        let check = |s: &StandState| {
            s.move_x.is_active()
                || s.move_y.is_active()
                || s.add_x.is_active()
                || s.add_y.is_active()
                || s.zoom_x.is_active()
                || s.zoom_y.is_active()
                || s.rotate.is_active()
                || s.fade_param.is_active()
                || s.shake.active
        };
        if pos < 0 {
            self.stands
                .values()
                .filter(|s| plane_id < 0 || s.plane_id == plane_id)
                .any(check)
        } else {
            self.stands.get(&pk(plane_id, pos)).is_some_and(check)
        }
    }

    fn finish_stand_anims(&mut self, plane_id: i32, pos: i32) {
        let finish_one = |s: &mut StandState| {
            s.move_x.finish();
            s.move_y.finish();
            s.add_x.finish();
            s.add_y.finish();
            s.zoom_x.finish();
            s.zoom_y.finish();
            s.rotate.finish();
            s.turn_x.finish();
            s.turn_y.finish();
            s.fade_param.finish();
            s.shake.stop();
        };
        if pos < 0 {
            for s in self.stands.values_mut() {
                if plane_id < 0 || s.plane_id == plane_id {
                    finish_one(s);
                }
            }
        } else if let Some(s) = self.stands.get_mut(&pk(plane_id, pos)) {
            finish_one(s);
        }
    }

    pub fn finish_all_animations(&mut self) {
        self.finish_transition();
        self.effects.fade_level.finish();
        self.effects.flash_level.finish();
        self.effects.sepia.finish();
        self.effects.zoom_x.finish();
        self.effects.zoom_y.finish();
        self.effects.zoom_cx.finish();
        self.effects.zoom_cy.finish();
        self.effects.rotate.finish();
        self.effects.shake.stop();
        for p in self.planes.values_mut() {
            p.move_x.finish();
            p.move_y.finish();
            p.plane_x.finish();
            p.plane_y.finish();
            p.scroll_x.finish();
            p.scroll_y.finish();
            p.zoom_x.finish();
            p.zoom_y.finish();
            p.fade_param.finish();
        }
        self.finish_object_anims(-1, -1);
        self.finish_stand_anims(-1, -1);
        self.clear_waits();
    }

    fn next_rand_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    fn next_rand_f32(state: &mut u64) -> f32 {
        (Self::next_rand_u64(state) & 0x00FF_FFFF) as f32 / 16_777_216.0
    }

    // -------------------------------------------------------------------------
    // User Input Handling (PC Mouse/Keyboard & Android Touch/Cursor)
    // -------------------------------------------------------------------------

    pub fn on_mouse_move(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) {
        if (self.mouse_x - vx).abs() > 0.25 || (self.mouse_y - vy).abs() > 0.25 {
            self.mouse_moved = true;
        }
        self.mouse_x = vx.clamp(0.0, self.db.screen_width as f32);
        self.mouse_y = vy.clamp(0.0, self.db.screen_height as f32);

        // Bottom-edge hover reveals ControlBar & Right-edge hover reveals SaveBar when in ADV mode (matches Windows NeXAS.)
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let bar_h = self.db.ui.bar_width.max(30) as f32;
        if self.persistent.config.cursor_mode {
            self.touch_bars_pinned = false;
        }
        if self.overlay == OverlayState::None && self.message.window_open && !self.select_btn.active
        {
            if self.persistent.config.control_bar_locked
                || self.touch_bars_pinned
                || self.mouse_y >= sh - bar_h - 14.0
            {
                self.control_bar_visible = true;
            } else if self.mouse_y < sh - bar_h - 48.0 {
                self.control_bar_visible = false;
            }
            if self.save_enabled && self.config_opt("adv_disp_0", 1) != 0 && !self.db.ui.save_bar_buttons.is_empty() {
                if self.save_bar_locked
                    || self.touch_bars_pinned
                    || self.mouse_x >= sw - bar_h - 14.0
                {
                    self.save_bar_visible = true;
                } else if self.mouse_x < sw - bar_h - 56.0 {
                    self.save_bar_visible = false;
                }
            } else {
                self.save_bar_visible = false;
            }
        } else {
            self.control_bar_visible = false;
            self.save_bar_visible = false;
            self.touch_bars_pinned = false;
        }

        // Smooth slider dragging in ConfigMenu when left mouse button is held
        if self.mouse_left_down {
            if let OverlayState::ConfigMenu { tab } = self.overlay {
                let controls = self.config_tab_controls(tab.min(8), metrics);
                for item in controls {
                    if matches!(item.kind, ConfigControlKind::Slider | ConfigControlKind::CharVoiceSlider)
                        && self.mouse_x >= item.rx - 16.0
                        && self.mouse_x <= item.rx + item.rw + 16.0
                        && self.mouse_y >= item.ry - 12.0
                        && self.mouse_y <= item.ry + item.rh + 12.0
                    {
                        let t = ((self.mouse_x - item.x) / item.slider_w.max(1.0)).clamp(0.0, 1.0);
                        if item.kind == ConfigControlKind::CharVoiceSlider {
                            self.persistent.config.char_voice_vol.insert(self.cfg_voice_tab, t);
                            self.saves.save_global(&self.persistent);
                        } else {
                            self.apply_config_slider(&item.key, t);
                        }
                        break;
                    }
                }
            }
        }

        // Update hovered HelpChip tooltip anchored to fixed hovered button rect (never follows mouse.)
        self.hovered_help = self.compute_hovered_help(self.mouse_x, self.mouse_y, metrics);

        if self.overlay != OverlayState::None {
            return;
        }

        if self.select_btn.active {
            let hit = self.hit_test_button_object(self.mouse_x, self.mouse_y, metrics);
            if hit != self.select_btn.hovered_obj {
                let prev = self.select_btn.hovered_obj;
                self.select_btn.hovered_obj = hit;
                if prev >= 0 {
                    self.dispatch_select_button_event(SELECTBUTTON_DELFOCUS, prev, metrics);
                }
                if hit >= 0 {
                    let se_disabled = self
                        .objects
                        .get(&pk(self.cur_plane, hit))
                        .or_else(|| self.objects.values().find(|o| o.id == hit))
                        .is_some_and(|o| (o.disable_se_mask & DISABLE_SYSTEMSE_CURSOR) != 0);
                    if !se_disabled {
                        self.play_system_se(SYSTEMSE_CURSOR);
                    }
                    self.dispatch_select_button_event(SELECTBUTTON_SETFOCUS, hit, metrics);
                }
            }
        } else if self.waiting_choice {
            self.hovered_choice = self.hit_test_choice(self.mouse_x, self.mouse_y);
        }
    }

    pub fn on_left_click(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) {
        self.on_mouse_move(vx, vy, metrics);
        self.mouse_left_clicked = true;

        // 1. Handle active native overlay UI first.
        if self.overlay != OverlayState::None {
            self.handle_overlay_click(vx, vy, metrics);
            return;
        }

        // 1b. Handle active fullscreen PlayMovie skip
        if self.fullscreen_movie.active {
            if self.fullscreen_movie.can_skip {
                self.videos.stop_fullscreen();
                self.fullscreen_movie.active = false;
            }
            return;
        }

        // 1c. Handle DisableInput(skipBank, 1) BEFORE raw WaitMovieObject/WaitSE skip so
        // Opening sequences wrapped in DisableInput(skipBank, 1) jump cleanly to the script's cleanup bank.
        if !self.input_enabled {
            if self.input_skip_bank >= 0 {
                let skip_bank = self.input_skip_bank;
                self.input_skip_bank = -1;
                self.input_enabled = true;
                self.clear_waits();
                self.finish_all_animations();
                if let Some(sc) = self.scripts.get(&to_lower_ascii(&self.cur_script_name)).cloned()
                {
                    self.cur_user_func = None;
                    self.call_stack.clear();
                    self.jump_to_bank(&sc.main, skip_bank, &[]);
                }
            }
            return;
        }

        // 2. Handle WaitMovieObject click skip, or WaitSE click skip when a foreground MovieObject is playing
        if self.wait_movie_obj_id != -2 && self.wait_movie_can_skip {
            self.wait_movie_obj_id = -2;
            self.wait_movie_can_skip = false;
            return;
        }
        if self.wait_se != -2 && (self.wait_se_can_skip || self.has_foreground_movie_object()) {
            let ch = self.wait_se;
            self.wait_se = -2;
            self.wait_se_can_skip = false;
            if let Ok(mut a) = self.audio.lock() {
                a.stop_se(ch);
            }
            return;
        }

        // 3. ControlBar, SaveBar, and floating Constagram HUD icon clicks when visible in ADV gameplay
        if self.control_bar_visible && self.handle_control_bar_click(vx, vy, metrics) {
            return;
        }
        if self.save_bar_visible && self.handle_save_bar_click(vx, vy, metrics) {
            return;
        }
        if self.touch_bars_pinned {
            self.touch_bars_pinned = false;
            if !self.persistent.config.control_bar_locked {
                self.control_bar_visible = false;
            }
            if !self.save_bar_locked {
                self.save_bar_visible = false;
            }
        }
        if let Some((cx, cy, cw, ch)) = self.consta_icon_rect(metrics) {
            if vx >= cx && vx <= cx + cw && vy >= cy && vy <= cy + ch {
                self.play_system_se(SYSTEMSE_MENU);
                self.open_constagram_menu(false);
                return;
            }
        }

        // 4. If user hid the message window, clicking restores it
        if self.fullscreen_movie.active {
            // Right-click / Escape always allows skipping fullscreen movie
            self.videos.stop_fullscreen();
            self.fullscreen_movie.active = false;
            return;
        }

        if self.message.window_hidden_by_user {
            self.message.window_hidden_by_user = false;
            return;
        }

        // 5. SelectButton (Title Screen / Map / Interactive Buttons)
        if self.select_btn.active {
            let hit = self.hit_test_button_object(vx, vy, metrics);
            if hit >= 0 {
                let se_disabled = self
                    .objects
                    .get(&pk(self.cur_plane, hit))
                    .or_else(|| self.objects.values().find(|o| o.id == hit))
                    .is_some_and(|o| (o.disable_se_mask & DISABLE_SYSTEMSE_SELECT) != 0);
                if !se_disabled {
                    self.play_system_se(SYSTEMSE_SELECT);
                }
                if self.select_btn.callback_bank >= 0 {
                    self.dispatch_select_button_event(SELECTBUTTON_SELECT, hit, metrics);
                } else {
                    self.select_btn.active = false;
                    self.val_int = hit;
                    self.val_is_str = false;
                }
            }
            return;
        }

        // 6. SelectMenu choices
        if self.waiting_choice {
            let idx = self.hit_test_choice(vx, vy);
            if idx >= 0 {
                if let Some(ch) = self.choices.get(idx as usize) {
                    if !ch.disabled {
                        let chosen_id = ch.id;
                        self.play_system_se(SYSTEMSE_SELECT);
                        self.waiting_choice = false;
                        self.choices.clear();
                        self.last_choice_rects.clear();
                        self.hovered_choice = -1;
                        self.val_int = chosen_id;
                        self.val_is_str = false;
                    }
                }
            }
            return;
        }

        // 7a. Explicit Wait(-1) key-input wait
        if self.wait_click_only {
            self.wait_click_only = false;
            self.wait_no_skip = false;
            self.val_int = 1;
            self.val_is_str = false;
            return;
        }

        // 7b. Clicking during skippable wait/transition skips the wait cleanly
        if self.is_waiting_timer() {
            if !self.wait_no_skip {
                self.finish_all_animations();
                self.val_int = 1;
                self.val_is_str = false;
            }
            return;
        }

        // 8. Dialogue click: resolve mid-line @k pause, finish text reveal, OR advance to next line
        if self.message.waiting_click {
            self.auto_mode = false;
            self.skip_mode = false;
            if self.message.mid_wait_click {
                self.message.mid_wait_click = false;
                self.message.mid_wait_is_page = false;
                self.message.pause_timer_ms = 0.0;
                self.process_message_inline_events(false);
                return;
            }
            let total = self.message.parsed.total_chars as f32;
            if self.message.revealed_chars + 0.5 < total {
                self.message.revealed_chars = total;
                self.message.pause_timer_ms = 0.0;
                self.process_message_inline_events(true);
            } else {
                // For backlog-only dummy messages (e.g. LIME phonechat after DelWindow with @d),
                // settle any in-flight bubble move/fade tween cleanly before advancing to the next bubble.
                if !self.message.window_open && self.message.parsed.has_d_tag {
                    self.finish_object_anims(-1, -1);
                }
                self.message.waiting_click = false;
                self.message.windowless_active = false;
                // Config SOUND "Jangan hentikan suara saat klik" (snd_vchk_2): keep voice playing if ON.
                if self.config_opt("snd_vchk_2", 0) == 0 {
                    self.audio_stop_voice();
                }
            }
        }
    }

    pub fn on_right_click(&mut self, metrics: &mut dyn AssetMetrics) {
        self.auto_mode = false;
        self.skip_mode = false;

        match self.overlay.clone() {
            OverlayState::ExtraMode {
                hide_ui: true,
                mode,
                char_tab,
                cg_page,
                consta_story,
                viewing_cg,
            } => {
                self.play_system_se(SYSTEMSE_CANCEL);
                self.overlay = OverlayState::ExtraMode {
                    mode,
                    char_tab,
                    cg_page,
                    consta_story,
                    hide_ui: false,
                    viewing_cg,
                };
                return;
            }
            OverlayState::ExtraMode {
                viewing_cg: Some(_),
                mode,
                char_tab,
                cg_page,
                consta_story,
                hide_ui,
            } => {
                self.play_system_se(SYSTEMSE_CANCEL);
                self.overlay = OverlayState::ExtraMode {
                    mode,
                    char_tab,
                    cg_page,
                    consta_story,
                    hide_ui,
                    viewing_cg: None,
                };
                return;
            }
            OverlayState::ConstagramMenu { story_mode, from_extra, .. } => {
                self.play_system_se(SYSTEMSE_CANCEL);
                if story_mode && !from_extra {
                    self.consta_story_char_idx = -1;
                    self.overlay = OverlayState::ConstagramMenu {
                        post_idx: 0,
                        story_mode: false,
                        from_extra: false,
                    };
                } else if from_extra {
                    let tab = self.consta_story_char_idx.clamp(0, 2) as usize;
                    self.overlay = OverlayState::ExtraMode {
                        mode: 4,
                        char_tab: tab,
                        cg_page: 0,
                        consta_story: story_mode,
                        hide_ui: false,
                        viewing_cg: None,
                    };
                } else {
                    self.overlay = OverlayState::None;
                }
                self.saves.save_global(&self.persistent);
                return;
            }
            OverlayState::ConfigMenu { .. } if self.cfg_font_color_open => {
                self.play_system_se(SYSTEMSE_CANCEL);
                self.cfg_font_color_open = false;
                return;
            }
            OverlayState::CheckWindow { action, .. } => {
                self.check_win_dont_ask = false;
                self.play_system_se(SYSTEMSE_CANCEL);
                match action {
                    CheckWindowAction::ScriptCheck(_) => {
                        self.val_int = 0;
                        self.val_is_str = false;
                        self.overlay = OverlayState::None;
                    }
                    CheckWindowAction::ConfirmPlayerName => {
                        self.overlay = OverlayState::PlayerNameMenu {
                            active_field: 0,
                            seiza_open: false,
                        };
                    }
                    CheckWindowAction::QuickJump(_) => {
                        self.overlay = OverlayState::BackLog { scroll: 0 };
                    }
                    _ => {
                        self.overlay = OverlayState::None;
                    }
                }
                return;
            }
            OverlayState::PlayerNameMenu {
                active_field,
                seiza_open,
            } => {
                self.play_system_se(SYSTEMSE_CANCEL);
                if seiza_open {
                    self.overlay = OverlayState::PlayerNameMenu {
                        active_field,
                        seiza_open: false,
                    };
                } else {
                    self.overlay = OverlayState::None;
                    self.pending_text_edit = None;
                    self.val_int = 0; // protdef.h: 0 = cancelled
                    self.val_is_str = false;
                }
                return;
            }
            OverlayState::ExtraMode { .. } => {
                self.play_system_se(SYSTEMSE_CANCEL);
                self.exit_extra_mode();
                return;
            }
            OverlayState::ProduceMenu {
                produce_id,
                selected_item,
                selected_touch,
                picking_touch,
            } => {
                if picking_touch {
                    self.play_system_se(SYSTEMSE_CANCEL);
                    self.overlay = OverlayState::ProduceMenu {
                        produce_id,
                        selected_item,
                        selected_touch,
                        picking_touch: false,
                    };
                }
                return;
            }
            OverlayState::None => {}
            _ => {
                self.play_system_se(SYSTEMSE_CANCEL);
                self.overlay = OverlayState::None;
                self.saves.save_global(&self.persistent);
                return;
            }
        }

        if self.fullscreen_movie.active {
            if self.fullscreen_movie.can_skip {
                self.videos.stop_fullscreen();
                self.fullscreen_movie.active = false;
            }
            return;
        }

        if !self.input_enabled {
            if self.input_skip_bank >= 0 {
                let skip_bank = self.input_skip_bank;
                self.input_skip_bank = -1;
                self.input_enabled = true;
                self.clear_waits();
                self.finish_all_animations();
                if let Some(sc) = self.scripts.get(&to_lower_ascii(&self.cur_script_name)).cloned()
                {
                    self.cur_user_func = None;
                    self.call_stack.clear();
                    self.jump_to_bank(&sc.main, skip_bank, &[]);
                }
            }
            return;
        }

        if self.wait_movie_obj_id != -2 {
            if self.wait_movie_can_skip {
                let id = self.wait_movie_obj_id;
                if id >= 0 {
                    self.videos.stop(id);
                }
                self.wait_movie_obj_id = -2;
                self.wait_movie_can_skip = false;
            }
            return;
        }

        if self.wait_se != -2 && (self.wait_se_can_skip || self.has_foreground_movie_object()) {
            let ch = self.wait_se;
            self.wait_se = -2;
            self.wait_se_can_skip = false;
            if let Ok(mut a) = self.audio.lock() {
                a.stop_se(ch);
            }
            return;
        }

        if self.is_movie_blocking() {
            return;
        }

        if self.message.window_hidden_by_user {
            self.message.window_hidden_by_user = false;
            self.play_system_se(SYSTEMSE_CANCEL);
            return;
        }

        if self.select_btn.active {
            if self.select_btn.can_cancel {
                self.play_system_se(SYSTEMSE_CANCEL);
                if self.select_btn.callback_bank >= 0 {
                    self.dispatch_select_button_event(SELECTBUTTON_CANCEL, -1, metrics);
                } else {
                    self.select_btn.active = false;
                    self.val_int = -1;
                    self.val_is_str = false;
                }
            }
            return;
        }

        if self.menu_enabled {
            // Dispatch only the configured right-click action (default slot 0 = CloseWindow).
            // Never open a generic SystemMenu popup when right-click is not applicable.
            let rc_cmd = self.effective_mouse_cmd(0);
            if rc_cmd > 0 && rc_cmd != 25 {
                self.trigger_command_anim(rc_cmd, metrics);
            }
        }
    }

    pub fn on_mouse_wheel(&mut self, delta_y: f32, metrics: &mut dyn AssetMetrics) {
        if delta_y.abs() < 0.01 {
            return;
        }
        match self.overlay.clone() {
            OverlayState::BackLog { scroll } => {
                let next_scroll = if delta_y > 0.0 {
                    scroll.saturating_add(1).min(self.backlog.len().saturating_sub(1))
                } else {
                    scroll.saturating_sub(1)
                };
                self.overlay = OverlayState::BackLog { scroll: next_scroll };
                return;
            }
            OverlayState::ExtraMode {
                mode,
                char_tab,
                cg_page,
                consta_story,
                hide_ui,
                viewing_cg: None,
            } if mode == 0 || mode == 2 || mode == 4 => {
                let em = &self.db.ui.extra_mode;
                let (total, per_page) = if mode == 0 {
                    (
                        self.extra_mode_cg_entries_for_tab(char_tab).len(),
                        (em.cg_cols.max(1) * em.cg_rows.max(1)) as usize,
                    )
                } else if mode == 2 {
                    (
                        self.extra_mode_replay_entries_for_tab(char_tab).len(),
                        (em.replay_cols.max(1) * em.replay_rows.max(1)) as usize,
                    )
                } else {
                    (
                        self.extra_consta_entries(char_tab, consta_story).len(),
                        (em.cg_cols.max(1) * em.cg_rows.max(1)) as usize,
                    )
                };
                let max_page = total.saturating_sub(1) / per_page.max(1);
                let next_page = if delta_y > 0.0 && cg_page > 0 {
                    cg_page - 1
                } else if delta_y < 0.0 && cg_page < max_page {
                    cg_page + 1
                } else {
                    cg_page
                };
                self.overlay = OverlayState::ExtraMode {
                    mode,
                    char_tab,
                    cg_page: next_page,
                    consta_story,
                    hide_ui,
                    viewing_cg: None,
                };
                return;
            }
            OverlayState::None => {}
            _ => return,
        }

        if self.select_btn.active {
            let ev = if delta_y > 0.0 {
                SELECTBUTTON_WHEELUP
            } else {
                SELECTBUTTON_WHEELDOWN
            };
            self.dispatch_select_button_event(ev, self.select_btn.hovered_obj, metrics);
        } else if delta_y > 0.0
            && self.is_adv_menu_allowed()
            && self.message.window_open
            && !self.backlog.is_empty()
        {
            self.play_system_se(SYSTEMSE_MENU);
            self.overlay = OverlayState::BackLog { scroll: 0 };
        } else if delta_y < 0.0
            && self.input_enabled
            && !self.is_movie_blocking()
            && self.message.waiting_click
        {
            self.on_left_click(self.mouse_x, self.mouse_y, metrics);
        }
    }

    /// Compute exact screen-space bounding box of a SceneObject (accounting for SPM bounds, origin & zoom.).
    pub fn object_screen_rect(&self, obj: &SceneObject, metrics: &mut dyn AssetMetrics) -> (f32, f32, f32, f32) {
        let (bl, bt, bw, bh) = match &obj.kind {
            ObjectKind::Image { file } => {
                let (w, h) = metrics.image_size(file);
                (0.0, 0.0, w.max(1) as f32, h.max(1) as f32)
            }
            ObjectKind::Anime {
                spm,
                anim_no,
                pat_override,
                ..
            } => {
                let b = metrics.spm_bounds(spm, *anim_no, *pat_override);
                if b.width() > 0 && b.height() > 0 {
                    (b.left as f32, b.top as f32, b.width() as f32, b.height() as f32)
                } else {
                    (0.0, 0.0, 160.0, 48.0)
                }
            }
            ObjectKind::FillRect { width, height, .. } => {
                (0.0, 0.0, (*width).max(1) as f32, (*height).max(1) as f32)
            }
            ObjectKind::Text { text, font_size, .. } => {
                let w = (text.chars().count() as f32 * (*font_size as f32) * 0.8).max(32.0);
                (0.0, 0.0, w, (*font_size).max(16) as f32)
            }
            ObjectKind::Visual { visual_no } => {
                if let Some(v) = self.db.visuals.get(*visual_no as usize) {
                    let (w, h) = metrics.image_size(&v.base_file);
                    (0.0, 0.0, w.max(1) as f32, h.max(1) as f32)
                } else {
                    (0.0, 0.0, self.db.screen_width as f32, self.db.screen_height as f32)
                }
            }
            ObjectKind::Stand { stand_no } => {
                if let Some(st) = self.db.stands.get(*stand_no as usize) {
                    let b = metrics.spm_bounds(&st.spm_file, st.anim_no, st.pat_no);
                    (b.left as f32, b.top as f32, b.width().max(1) as f32, b.height().max(1) as f32)
                } else {
                    (0.0, 0.0, 200.0, 400.0)
                }
            }
            ObjectKind::Movie { .. } => {
                let (mw, mh) = self.videos.dimensions(video_key(obj.plane_id, obj.id));
                let w = if mw > 0 { mw as f32 } else { self.db.screen_width as f32 };
                let h = if mh > 0 { mh as f32 } else { self.db.screen_height as f32 };
                (0.0, 0.0, w, h)
            }
        };

        let (pl_x, pl_y, sx, sy) = self
            .planes
            .get(&obj.plane_id)
            .map(|p| {
                (
                    p.plane_x.value(),
                    p.plane_y.value(),
                    p.scroll_x.value(),
                    p.scroll_y.value(),
                )
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0));
        let no_link = (obj.attr & OBJATTR_NOLINKPLANE) != 0;
        let no_scroll = (obj.attr & OBJATTR_NOSCROLL) != 0;
        let ax = obj.act_x()
            + obj.origin_x
            + if no_link { 0.0 } else { pl_x }
            - if no_scroll { 0.0 } else { sx };
        let ay = obj.act_y()
            + obj.origin_y
            + if no_link { 0.0 } else { pl_y }
            - if no_scroll { 0.0 } else { sy };
        let zx = (obj.zoom_x.value() / 100.0).max(0.01);
        let zy = (obj.zoom_y.value() / 100.0).max(0.01);
        let is_anime = matches!(obj.kind, ObjectKind::Anime { .. });
        let cx = if obj.has_custom_zoom_center {
            obj.zoom_cx
        } else if is_anime {
            0.0
        } else {
            bl + bw * 0.5
        };
        let cy = if obj.has_custom_zoom_center {
            obj.zoom_cy
        } else if is_anime {
            0.0
        } else {
            bt + bh * 0.5
        };

        let left = ax + cx + (bl - cx) * zx;
        let top = ay + cy + (bt - cy) * zy;
        let right = ax + cx + (bl + bw - cx) * zx;
        let bottom = ay + cy + (bt + bh - cy) * zy;
        (left.min(right), top.min(bottom), (right - left).abs(), (bottom - top).abs())
    }

    /// Hit-test active ButtonObjects (higher plane / ID wins; uses per-layer rects for multi-layer Anime SPMs.).
    pub fn hit_test_button_object(&self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> i32 {
        for obj in self.objects.values().rev() {
            if !obj.is_button || !obj.button_selectable || obj.hidden {
                continue;
            }
            if !self.planes.get(&obj.plane_id).is_some_and(|p| p.visible) {
                continue;
            }
            if let ObjectKind::Anime {
                spm,
                anim_no,
                pat_override,
                ..
            } = &obj.kind
            {
                let rects = metrics.spm_layer_rects(spm, *anim_no, *pat_override);
                if !rects.is_empty() {
                    let (pl_x, pl_y, sx, sy) = self
                        .planes
                        .get(&obj.plane_id)
                        .map(|p| {
                            (
                                p.plane_x.value(),
                                p.plane_y.value(),
                                p.scroll_x.value(),
                                p.scroll_y.value(),
                            )
                        })
                        .unwrap_or((0.0, 0.0, 0.0, 0.0));
                    let no_link = (obj.attr & OBJATTR_NOLINKPLANE) != 0;
                    let no_scroll = (obj.attr & OBJATTR_NOSCROLL) != 0;
                    let ax = obj.act_x()
                        + obj.origin_x
                        + if no_link { 0.0 } else { pl_x }
                        - if no_scroll { 0.0 } else { sx };
                    let ay = obj.act_y()
                        + obj.origin_y
                        + if no_link { 0.0 } else { pl_y }
                        - if no_scroll { 0.0 } else { sy };
                    let zx = (obj.zoom_x.value() / 100.0).max(0.01);
                    let zy = (obj.zoom_y.value() / 100.0).max(0.01);
                    let cx = if obj.has_custom_zoom_center { obj.zoom_cx } else { 0.0 };
                    let cy = if obj.has_custom_zoom_center { obj.zoom_cy } else { 0.0 };
                    for b in rects {
                        let l = ax + cx + (b.left as f32 - cx) * zx;
                        let t = ay + cy + (b.top as f32 - cy) * zy;
                        let r = ax + cx + (b.right as f32 - cx) * zx;
                        let bot = ay + cy + (b.bottom as f32 - cy) * zy;
                        let (x0, x1) = (l.min(r), l.max(r));
                        let (y0, y1) = (t.min(bot), t.max(bot));
                        if vx >= x0 && vx <= x1 && vy >= y0 && vy <= y1 {
                            return obj.id;
                        }
                    }
                    continue;
                }
            }
            let (rx, ry, rw, rh) = self.object_screen_rect(obj, metrics);
            if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                if obj.button_pixel_hit {
                    if let ObjectKind::Image { file } = &obj.kind {
                        let (iw, ih) = metrics.image_size(file);
                        if iw > 0 && ih > 0 && rw > 0.0 && rh > 0.0 {
                            let lx = (((vx - rx) / rw) * iw as f32) as i32;
                            let ly = (((vy - ry) / rh) * ih as f32) as i32;
                            if metrics.image_alpha_at(file, lx, ly) < 16 {
                                continue;
                            }
                        }
                    }
                }
                return obj.id;
            }
        }
        -1
    }

    pub fn choice_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        if self.last_choice_rects.len() == self.choices.len() && !self.last_choice_rects.is_empty() {
            return self.last_choice_rects.clone();
        }
        let count = self.choices.len();
        if count == 0 {
            return Vec::new();
        }
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let btn_h = (self.db.ui.choice_font.height.max(30) as f32 + 12.0).clamp(48.0, 76.0);
        let step_y = (self.db.ui.select_step_y.max(50) as f32).max(btn_h + 12.0);
        let max_chars = self
            .choices
            .iter()
            .map(|c| c.text.chars().count())
            .max()
            .unwrap_or(0);
        let cw = self.db.ui.choice_font.width.max(22) as f32;
        let est_text_w = max_chars as f32 * cw * 0.72 + 120.0;
        let btn_w = (self.db.ui.select_min_width.max(300) as f32)
            .max(est_text_w)
            .min(sw * 0.90);
        let total_h = (count as f32 - 1.0) * step_y + btn_h;
        let avail_h = if self.message.window_open && self.db.ui.msg_win_y > 240 {
            self.db.ui.msg_win_y as f32
        } else {
            sh
        };
        let start_y = ((avail_h - total_h) * 0.5).max(48.0);
        let x = (sw - btn_w) * 0.5;
        (0..count)
            .map(|i| (x, start_y + i as f32 * step_y, btn_w, btn_h))
            .collect()
    }

    fn hit_test_choice(&self, vx: f32, vy: f32) -> i32 {
        for (i, (x, y, w, h)) in self.choice_rects().into_iter().enumerate() {
            if vx >= x && vx <= x + w && vy >= y && vy <= y + h {
                return i as i32;
            }
        }
        -1
    }

    /// Shared exact native ControlBar geometry docked at the BOTTOM of the screen (matching Windows NeXAS).
    /// Returns `(bar_x, bar_y, Vec<(btn_idx, rx, ry, rw, rh, anim_normal, anim_off, help)>)`.
    pub fn control_bar_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> (f32, f32, Vec<(usize, f32, f32, f32, f32, i32, i32, String)>) {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::ControlBar);
        let sh = self.db.screen_height as f32;
        let mut bar_h = ui.bar_width.max(30) as f32;
        let bar_x = ui.control_bar_x as f32;
        for b in &ui.control_bar_buttons {
            if b.anim_normal >= 0 {
                let bb = metrics.spm_bounds(&spm, b.anim_normal, -1);
                let bottom = (b.y + bb.bottom) as f32;
                if bottom > bar_h {
                    bar_h = bottom;
                }
            }
        }
        let bar_y = sh - bar_h;
        let mut out = Vec::new();
        for (i, b) in ui.control_bar_buttons.iter().enumerate() {
            if b.anim_normal < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, b.anim_normal, -1);
            let w = bb.width().max(36) as f32;
            let h = bb.height().max(28) as f32;
            out.push((
                i,
                bar_x + b.x as f32 + bb.left as f32,
                bar_y + b.y as f32 + bb.top as f32,
                w,
                h,
                b.anim_normal,
                b.anim_off,
                b.help.clone(),
            ));
        }
        (bar_x, bar_y, out)
    }

    fn handle_control_bar_click(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> bool {
        let sh = self.db.screen_height as f32;
        let bar_h = self.db.ui.bar_width.max(30) as f32;
        if vy < sh - bar_h - 16.0 {
            return false;
        }
        let (_, _, btns) = self.control_bar_rects(metrics);
        for (idx, rx, ry, rw, rh, _, _, _) in btns {
            if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                self.play_system_se(SYSTEMSE_SELECT);
                // ControlBar button indices match Config/button.txt cat 1 (15 slots in modern, 12 in legacy).
                let legacy = self.db.ui.control_bar_buttons.len() <= 12;
                let action = if legacy {
                    match idx {
                        0 => 0,  // lock
                        1 => 1,  // hide window
                        2 => 3,  // replay voice
                        4 => 5,  // backlog
                        5 => 6,  // auto
                        6 => 7,  // skip
                        8 => 9,  // save
                        9 => 10, // load
                        10 => 13,// config
                        11 => 14,// title
                        _ => 99,
                    }
                } else {
                    idx
                };
                match action {
                    0 => {
                        self.persistent.config.control_bar_locked =
                            !self.persistent.config.control_bar_locked;
                        self.saves.save_global(&self.persistent);
                    }
                    1 => self.message.window_hidden_by_user = true,
                    3 => {
                        if !self.message.parsed.voice_id.is_empty() {
                            let vid = self.message.parsed.voice_id.clone();
                            self.play_voice_file(&vid);
                        }
                    }
                    5 => self.overlay = OverlayState::BackLog { scroll: 0 },
                    6 => self.auto_mode = !self.auto_mode,
                    7 => self.skip_mode = !self.skip_mode,
                    9 => {
                        if self.save_enabled {
                            self.overlay = OverlayState::SaveMenu {
                                page: 0,
                                tool_mode: SaveToolMode::Normal,
                                move_src: None,
                            };
                        } else if !self.save_disabled_msg.is_empty() {
                            let msg = self.save_disabled_msg.clone();
                            self.show_info_message(msg, InfoMsgKind::Error);
                        }
                    }
                    10 => {
                        self.overlay = OverlayState::LoadMenu {
                            page: 0,
                            tool_mode: SaveToolMode::Normal,
                            move_src: None,
                        };
                    }
                    12 => self.overlay = OverlayState::SystemMenu,
                    13 => self.overlay = OverlayState::ConfigMenu { tab: 0 },
                    14 => {
                        if self.return_title_enabled {
                            if self.confirm_enabled(12) {
                                let rt_anim = if self.db.ui.check_win_return_title_anim >= 0 {
                                    self.db.ui.check_win_return_title_anim
                                } else {
                                    12
                                };
                                self.overlay = OverlayState::CheckWindow {
                                    anim_idx: rt_anim,
                                    prompt: "Return to Title?".into(),
                                    action: CheckWindowAction::ReturnTitle,
                                };
                            } else {
                                self.return_to_title();
                            }
                        }
                    }
                    _ => {}
                }
                return true;
            }
        }
        false
    }

    /// Shared exact native SystemBar button geometry docked at the BOTTOM of the screen (matching Windows NeXAS.).
    /// Returns `(bar_x, bar_y, Vec<(btn_idx, x, y, w, h, anim, help)>)`.
    pub fn system_bar_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> (f32, f32, Vec<(usize, f32, f32, f32, f32, i32, String)>) {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::SystemBar);
        let sh = self.db.screen_height as f32;
        let mut bar_h = ui.bar_width.max(30) as f32;
        let bar_x = ui.system_bar_x.clamp(0, (self.db.screen_width - 200).max(0)) as f32;
        for b in &ui.system_bar_buttons {
            if b.anim_normal >= 0 {
                let bb = metrics.spm_bounds(&spm, b.anim_normal, -1);
                let bottom = (b.y + bb.bottom) as f32;
                if bottom > bar_h {
                    bar_h = bottom;
                }
            }
        }
        let bar_y = sh - bar_h;
        let mut out = Vec::new();
        for (i, b) in ui.system_bar_buttons.iter().enumerate() {
            if b.anim_normal < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, b.anim_normal, -1);
            let w = bb.width().max(48) as f32;
            let h = bb.height().max(28) as f32;
            out.push((
                i,
                bar_x + b.x as f32 + bb.left as f32,
                bar_y + b.y as f32 + bb.top as f32,
                w,
                h,
                b.anim_normal,
                b.help.clone(),
            ));
        }
        (bar_x, bar_y, out)
    }

    fn handle_system_bar_click(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> bool {
        let (_, _, btns) = self.system_bar_rects(metrics);
        for (idx, rx, ry, rw, rh, _, _) in btns {
            if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                self.play_system_se(SYSTEMSE_SELECT);
                match idx {
                    0 => {
                        if self.save_enabled {
                            self.overlay = OverlayState::SaveMenu {
                                page: 0,
                                tool_mode: SaveToolMode::Normal,
                                move_src: None,
                            };
                        } else if !self.save_disabled_msg.is_empty() {
                            let msg = self.save_disabled_msg.clone();
                            self.show_info_message(msg, InfoMsgKind::Error);
                        }
                    }
                    1 => {
                        self.overlay = OverlayState::LoadMenu {
                            page: 0,
                            tool_mode: SaveToolMode::Normal,
                            move_src: None,
                        };
                    }
                    2 => self.overlay = OverlayState::ConfigMenu { tab: 0 },
                    3 => {
                        if self.return_title_enabled {
                            if self.confirm_enabled(12) {
                                let rt_anim = if self.db.ui.check_win_return_title_anim >= 0 {
                                    self.db.ui.check_win_return_title_anim
                                } else {
                                    12
                                };
                                self.overlay = OverlayState::CheckWindow {
                                    anim_idx: rt_anim,
                                    prompt: "Return to Title Screen?".into(),
                                    action: CheckWindowAction::ReturnTitle,
                                };
                            } else {
                                self.return_to_title();
                            }
                        }
                    }
                    4 => {
                        if self.confirm_enabled(13) {
                            let ex_anim = if self.db.ui.check_win_exit_anim >= 0 {
                                self.db.ui.check_win_exit_anim
                            } else {
                                13
                            };
                            self.overlay = OverlayState::CheckWindow {
                                anim_idx: ex_anim,
                                prompt: "Exit Game?".into(),
                                action: CheckWindowAction::ExitGame,
                            };
                        } else {
                            self.exit_requested = true;
                        }
                    }
                    _ => self.overlay = OverlayState::None,
                }
                return true;
            }
        }
        false
    }

    /// Shared exact native Save/Load TabBar button geometry `(tab_y, Vec<(btn_idx, x, y, w, h, on, off, help)>)`.
    /// Indices 0..10 = Normal pages 1..10, 10..12 = AutoSave 1..2, 12 = QuickSave, 13 = Move, 14 = Delete, 15 = EditComment.
    pub fn save_tab_rects(&self, metrics: &mut dyn AssetMetrics) -> (f32, Vec<(usize, f32, f32, f32, f32, i32, i32, String)>) {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::TabBar);
        let tab_y = ui.tab_bar_y.clamp(24, 110) as f32;
        let mut out = Vec::new();
        for (p, b) in ui.tab_bar_buttons.iter().take(16).enumerate() {
            let a = if b.anim_normal >= 0 { b.anim_normal } else { b.anim_off };
            if a < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, a, -1);
            if bb.width() <= 0 || bb.height() <= 0 {
                continue;
            }
            out.push((
                p,
                b.x as f32 + bb.left as f32,
                tab_y + b.y as f32 + bb.top as f32,
                bb.width() as f32,
                bb.height() as f32,
                b.anim_normal,
                b.anim_off,
                b.help.clone(),
            ));
        }
        (tab_y, out)
    }

    /// Right-edge hover SaveBar button geometry in ADV gameplay (`Save.spm` + `button.dat` cat 2).
    pub fn save_bar_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> (f32, Vec<(usize, f32, f32, f32, f32, i32, i32, String)>) {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::Save);
        let sw = self.db.screen_width as f32;
        let bar_w = ui.bar_width.max(40) as f32;
        let bar_x = sw - bar_w;
        let mut out = Vec::new();
        for (i, b) in ui.save_bar_buttons.iter().enumerate() {
            if b.anim_normal < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, b.anim_normal, -1);
            let w = bb.width().max(32) as f32;
            let h = bb.height().max(32) as f32;
            out.push((
                i,
                bar_x + b.x as f32 + bb.left as f32,
                b.y as f32 + bb.top as f32,
                w,
                h,
                b.anim_normal,
                b.anim_off,
                b.help.clone(),
            ));
        }
        (bar_x, out)
    }

    fn handle_save_bar_click(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> bool {
        let (bar_x, btns) = self.save_bar_rects(metrics);
        if vx < bar_x - 8.0 {
            return false;
        }
        for (idx, rx, ry, rw, rh, _, _, _) in btns {
            if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                self.play_system_se(SYSTEMSE_SELECT);
                if idx == 0 {
                    self.save_bar_scroll = self.save_bar_scroll.saturating_sub(1);
                } else if idx == 21 {
                    self.save_bar_scroll = (self.save_bar_scroll + 1).min(108);
                } else if idx == 22 {
                    self.save_bar_locked = !self.save_bar_locked;
                } else if (1..=20).contains(&idx) {
                    let slot = self.save_bar_scroll + (idx - 1);
                    if self.confirm_enabled(0) {
                        self.overlay = OverlayState::CheckWindow {
                            anim_idx: self.check_win_anim(0),
                            prompt: format!("Save to Slot #{}?", slot + 1),
                            action: CheckWindowAction::SaveSlot(slot),
                        };
                    } else {
                        self.pending_save_slot = Some(slot);
                    }
                }
                return true;
            }
        }
        false
    }

    /// Shared ConfigMenu panel Y origin computed from Config.spm and TabBar.spm bounds.
    pub fn config_panel_y(&self, metrics: &mut dyn AssetMetrics) -> f32 {
        let ui = &self.db.ui;
        let cfg_spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::Config);
        let tab_spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::TabBar);
        let cfg_a = ui.config_menu_anims[0];
        let cfg_b = if cfg_a >= 0 {
            metrics.spm_bounds(&cfg_spm, cfg_a, -1)
        } else {
            Default::default()
        };
        if cfg_b.top < 0 {
            return (-cfg_b.top) as f32;
        }
        let tab_bg_h = if ui.tab_bar_config_anim >= 0 {
            metrics.spm_bounds(&tab_spm, ui.tab_bar_config_anim, -1).height().max(35)
        } else {
            35
        };
        let from_top = ui.tab_bar_y.clamp(24, 110) + tab_bg_h;
        if ui.uses_split_ui_spms && cfg_b.bottom > 0 && cfg_b.bottom < self.db.screen_height {
            let from_bot = (self.db.screen_height - ui.bar_width.max(30) - cfg_b.bottom).max(ui.tab_bar_y);
            from_top.max(from_bot) as f32
        } else {
            from_top as f32
        }
    }

    /// Shared exact native Config TabBar button geometry `(tab_y, Vec<(tab_idx, x, y, w, h, on, off)>)`.
    pub fn config_tab_rects(&self, metrics: &mut dyn AssetMetrics) -> (f32, Vec<(usize, f32, f32, f32, f32, i32, i32)>) {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::TabBar);
        let tab_y = ui.tab_bar_y.clamp(24, 110) as f32;
        let mut out = Vec::new();
        for (t_idx, b) in ui.tab_bar_buttons.iter().skip(16).take(11).enumerate() {
            let a = if b.anim_normal >= 0 { b.anim_normal } else { b.anim_off };
            if a < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, a, -1);
            if bb.width() <= 0 || bb.height() <= 0 {
                continue;
            }
            out.push((
                t_idx,
                b.x as f32 + bb.left as f32,
                tab_y + b.y as f32 + bb.top as f32,
                bb.width() as f32,
                bb.height() as f32,
                b.anim_normal,
                b.anim_off,
            ));
        }
        (tab_y, out)
    }

    /// Shared exact native Config controls for ALL 9 tabs (radios, checkboxes, sliders, test buttons, buttonex).
    pub fn config_tab_controls(
        &self,
        tab: usize,
        metrics: &mut dyn AssetMetrics,
    ) -> Vec<ConfigControlItem> {
        let ui = &self.db.ui;
        let cfg = &self.persistent.config;
        let y_off = self.config_panel_y(metrics);
        let cfg_spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::Config);
        let mut out = Vec::new();

        let get_opt = |k: &str, def: i32| -> i32 {
            cfg.option_flags.get(k).copied().unwrap_or(def)
        };

        #[allow(clippy::too_many_arguments)]
        fn push_btn_fn(
            out: &mut Vec<ConfigControlItem>,
            metrics: &mut dyn AssetMetrics,
            cfg_spm: &str,
            y_off: f32,
            b: &nexas_assets::UiButtonDef,
            key: String,
            kind: ConfigControlKind,
            active: bool,
            slider_val: f32,
            use_slider_spm: bool,
        ) {
            let x = b.x as f32;
            let y = b.y as f32 + y_off;
            if use_slider_spm {
                if b.slider_width <= 0 || b.anim_normal < 0 {
                    return;
                }
                let sw_px = b.slider_width as f32;
                out.push(ConfigControlItem {
                    key,
                    kind,
                    rx: x - 12.0,
                    ry: y - 18.0,
                    rw: sw_px + 24.0,
                    rh: 36.0,
                    x,
                    y,
                    slider_w: sw_px,
                    anim_on: b.anim_normal,
                    anim_off: b.anim_off,
                    anim_cursor: b.anim_cursor,
                    active,
                    slider_val: slider_val.clamp(0.0, 1.0),
                    help: b.help.clone(),
                    use_slider_spm: true,
                });
                return;
            }
            let sample_anim = if b.anim_normal >= 0 {
                b.anim_normal
            } else if b.anim_off >= 0 {
                b.anim_off
            } else {
                b.anim_cursor
            };
            if sample_anim < 0 {
                return;
            }
            let bb = metrics.spm_bounds(cfg_spm, sample_anim, -1);
            if bb.width() <= 0 || bb.height() <= 0 {
                return;
            }
            out.push(ConfigControlItem {
                key,
                kind,
                rx: x + bb.left as f32,
                ry: y + bb.top as f32,
                rw: bb.width() as f32,
                rh: bb.height() as f32,
                x,
                y,
                slider_w: 0.0,
                anim_on: b.anim_normal,
                anim_off: b.anim_off,
                anim_cursor: b.anim_cursor,
                active,
                slider_val: 0.0,
                help: b.help.clone(),
                use_slider_spm: false,
            });
        }

        macro_rules! push_btn {
            ($out:expr, $b:expr, $key:expr, $kind:expr, $active:expr, $sval:expr, $use_sl:expr) => {
                push_btn_fn($out, metrics, &cfg_spm, y_off, $b, $key, $kind, $active, $sval, $use_sl)
            };
        }

        macro_rules! push_radio_pairs {
            ($out:expr, $sec_idx:expr, $prefix:expr, $start:expr, $count_pairs:expr, $defaults:expr) => {
                if let Some(sec) = ui.config_sections.get($sec_idx) {
                    let defs: &[i32] = $defaults;
                    for p in 0..$count_pairs {
                        let i0 = $start + p * 2;
                        let i1 = i0 + 1;
                        let key = format!("{}_{}", $prefix, p);
                        let def = defs.get(p).copied().unwrap_or(1);
                        let cur = get_opt(&key, def);
                        if let Some(b0) = sec.get(i0) {
                            push_btn!($out, b0, key.clone(), ConfigControlKind::Radio { group_val: 1 }, cur == 1, 0.0, false);
                        }
                        if let Some(b1) = sec.get(i1) {
                            push_btn!($out, b1, key, ConfigControlKind::Radio { group_val: 0 }, cur == 0, 0.0, false);
                        }
                    }
                }
            };
        }

        macro_rules! push_radio_group {
            ($out:expr, $sec_idx:expr, $key:expr, $start:expr, $count:expr, $def:expr) => {
                if let Some(sec) = ui.config_sections.get($sec_idx) {
                    let cur = get_opt($key, $def);
                    for g in 0..$count {
                        if let Some(b) = sec.get($start + g) {
                            push_btn!(
                                $out,
                                b,
                                $key.to_owned(),
                                ConfigControlKind::Radio { group_val: g as i32 },
                                cur == g as i32,
                                0.0,
                                false
                            );
                        }
                    }
                }
            };
        }

        match tab {
            0 => {
                // ADV Tab: sec 0 (Display 7 pairs), sec 1 (Stand 2 pairs), sec 2 (MsgWin slider + 3 pairs + 2 checks)
                push_radio_pairs!(&mut out, 0, "adv_disp", 0, 7, &[1, 1, 1, 0, 0, 0, 1]);
                push_radio_pairs!(&mut out, 1, "adv_stand", 0, 2, &[1, 1]);
                if let Some(sec) = ui.config_sections.get(2) {
                    if let Some(b) = sec.first() {
                        push_btn!(&mut out, b, "window_alpha".into(), ConfigControlKind::Slider, true, cfg.window_alpha as f32 / 32.0, true);
                    }
                    let mw_vals = [
                        i32::from(cfg.show_already_icon),
                        i32::from(cfg.show_wait_icon),
                        i32::from(cfg.show_msg_line),
                    ];
                    let mw_keys = ["adv_already_icon", "adv_wait_icon", "adv_msg_line"];
                    for p in 0..3 {
                        let cur = mw_vals[p];
                        if let Some(b0) = sec.get(1 + p * 2) {
                            push_btn!(&mut out, b0, mw_keys[p].into(), ConfigControlKind::Radio { group_val: 1 }, cur == 1, 0.0, false);
                        }
                        if let Some(b1) = sec.get(2 + p * 2) {
                            push_btn!(&mut out, b1, mw_keys[p].into(), ConfigControlKind::Radio { group_val: 0 }, cur == 0, 0.0, false);
                        }
                    }
                    for ci in 7..sec.len() {
                        let k = format!("adv_chk_{ci}");
                        let active = get_opt(&k, 0) != 0;
                        push_btn!(&mut out, &sec[ci], k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
            }
            1 => {
                // SYSTEM Tab: sec 3 (Screen/WinSize/Func), sec 4 (8 checkboxes), sec 5 (4 AutoSave pairs), sec 6 (NextJump pair)
                push_radio_group!(&mut out, 3, "sys_screen_mode", 0, 3, 2);
                push_radio_group!(&mut out, 3, "sys_win_size", 3, 8, 5);
                if let Some(sec) = ui.config_sections.get(3) {
                    let defs = [0, 0, i32::from(cfg.show_help_chip), 1];
                    let keys = ["sys_autoupdate", "sys_autoload", "sys_help_chip", "sys_infomsg"];
                    for p in 0..4 {
                        let cur = if p == 2 { i32::from(cfg.show_help_chip) } else { get_opt(keys[p], defs[p]) };
                        if let Some(b0) = sec.get(11 + p * 2) {
                            push_btn!(&mut out, b0, keys[p].into(), ConfigControlKind::Radio { group_val: 1 }, cur == 1, 0.0, false);
                        }
                        if let Some(b1) = sec.get(12 + p * 2) {
                            push_btn!(&mut out, b1, keys[p].into(), ConfigControlKind::Radio { group_val: 0 }, cur == 0, 0.0, false);
                        }
                    }
                }
                if let Some(sec) = ui.config_sections.get(4) {
                    for (ci, b) in sec.iter().enumerate() {
                        let k = format!("sys_beh_{ci}");
                        let active = get_opt(&k, if ci == 0 || ci == 1 { 1 } else { 0 }) != 0;
                        push_btn!(&mut out, b, k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
                push_radio_pairs!(&mut out, 5, "sys_autosave", 0, 4, &[1, 0, 0, 0]);
                push_radio_pairs!(&mut out, 6, "sys_nextjump", 0, 1, &[1]);
            }
            2 => {
                // DISPLAY Tab: sec 7 (15 confirm pairs), sec 8 (MenuBG RGB/Alpha/Interlace), sec 9 (Effect speeds)
                push_radio_pairs!(&mut out, 7, "disp_confirm", 0, 15, &[1; 15]);
                if let Some(sec) = ui.config_sections.get(8) {
                    for (si, b) in sec.iter().enumerate() {
                        if b.slider_width > 0 && b.anim_normal >= 0 {
                            let k = format!("disp_bg_{si}");
                            let val = get_opt(&k, 50) as f32 / 100.0;
                            push_btn!(&mut out, b, k, ConfigControlKind::Slider, true, val, true);
                        }
                    }
                }
                if let Some(sec) = ui.config_sections.get(9) {
                    for (si, b) in sec.iter().enumerate() {
                        if b.slider_width > 0 && b.anim_normal >= 0 {
                            let k = if si == 0 { "effect_speed".to_owned() } else { format!("disp_eff_{si}") };
                            let val = if si == 0 { cfg.effect_speed } else { get_opt(&k, 50) as f32 / 100.0 };
                            push_btn!(&mut out, b, k, ConfigControlKind::Slider, true, val, true);
                        }
                    }
                }
            }
            3 => {
                // MESSAGE Tab: sec 10, sec 11, sec 12
                if let Some(sec) = ui.config_sections.get(10) {
                    if let Some(b) = sec.first() {
                        push_btn!(&mut out, b, "text_speed".into(), ConfigControlKind::Slider, true, cfg.text_speed as f32 / 32.0, true);
                    }
                    if let Some(b) = sec.get(2) {
                        push_btn!(&mut out, b, "font_prev".into(), ConfigControlKind::FontCycle { delta: -1 }, true, 0.0, false);
                    }
                    if let Some(b) = sec.get(3) {
                        push_btn!(&mut out, b, "font_next".into(), ConfigControlKind::FontCycle { delta: 1 }, true, 0.0, false);
                    }
                    push_radio_group!(&mut out, 10, "msg_grad", 4, 4, ui.default_font_grad.clamp(0, 3));
                    push_radio_group!(&mut out, 10, "msg_bold", 8, 3, ui.default_font_bold.clamp(0, 2));
                    push_radio_group!(&mut out, 10, "msg_outline", 11, 3, ui.default_font_outline.clamp(0, 2));
                    push_radio_group!(&mut out, 10, "msg_shadow", 14, 3, ui.default_font_shadow.clamp(0, 2));
                    let skip_all = i32::from(cfg.skip_all_text);
                    if let Some(b0) = sec.get(17) {
                        push_btn!(&mut out, b0, "msg_skip_mode".into(), ConfigControlKind::Radio { group_val: 1 }, skip_all == 1, 0.0, false);
                    }
                    if let Some(b1) = sec.get(18) {
                        push_btn!(&mut out, b1, "msg_skip_mode".into(), ConfigControlKind::Radio { group_val: 0 }, skip_all == 0, 0.0, false);
                    }
                    push_radio_pairs!(&mut out, 10, "msg_punct", 19, 1, &[1]);
                    for &ci in &[21usize, 22, 23, 24, 30] {
                        if let Some(b) = sec.get(ci) {
                            let k = format!("msg_chk_{ci}");
                            let active = get_opt(&k, 0) != 0;
                            push_btn!(&mut out, b, k, ConfigControlKind::Checkbox, active, 0.0, false);
                        }
                    }
                    for ci in 26..29 {
                        if let Some(b) = sec.get(ci) {
                            if b.slider_width > 0 && b.anim_normal >= 0 {
                                let k = format!("msg_rgb_{ci}");
                                let val = get_opt(&k, 100) as f32 / 100.0;
                                push_btn!(&mut out, b, k, ConfigControlKind::Slider, true, val, true);
                            }
                        }
                    }
                    // Font color dropdown trigger ("文字色" at config_strings[2] or sec[25])
                    if let Some(cs2) = ui.config_strings.get(2) {
                        out.push(ConfigControlItem {
                            key: "font_color_dd".into(),
                            kind: ConfigControlKind::FontColorDropdown,
                            rx: cs2.x as f32 - 120.0,
                            ry: cs2.y as f32 + y_off - 18.0,
                            rw: 240.0,
                            rh: 36.0,
                            x: cs2.x as f32,
                            y: cs2.y as f32 + y_off,
                            slider_w: 0.0,
                            anim_on: -1,
                            anim_off: -1,
                            anim_cursor: -1,
                            active: self.cfg_font_color_open,
                            slider_val: 0.0,
                            help: String::new(),
                            use_slider_spm: false,
                        });
                    }
                }
                if let Some(sec) = ui.config_sections.get(11) {
                    if let Some(b) = sec.first() {
                        push_btn!(&mut out, b, "auto_speed".into(), ConfigControlKind::Slider, true, cfg.auto_speed as f32 / 32.0, true);
                    }
                    for ci in 1..sec.len() {
                        let k = format!("msg_auto_chk_{ci}");
                        let active = get_opt(&k, if ci == 1 { 1 } else { 0 }) != 0;
                        push_btn!(&mut out, &sec[ci], k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
                if let Some(sec) = ui.config_sections.get(12) {
                    if let Some(b) = sec.first() {
                        push_btn!(&mut out, b, "skip_speed".into(), ConfigControlKind::Slider, true, cfg.skip_speed, true);
                    }
                    for ci in 1..sec.len() {
                        let k = format!("msg_skip_chk_{ci}");
                        let active = get_opt(&k, if ci == 1 { 1 } else { 0 }) != 0;
                        push_btn!(&mut out, &sec[ci], k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
            }
            4 => {
                // SOUND Tab: sec 13, sec 14
                if let Some(sec) = ui.config_sections.get(13) {
                    let sl_map: [(usize, &str, f32); 6] = [
                        (0, "vol_master", cfg.master_vol),
                        (1, "vol_bgm", cfg.bgm_vol),
                        (3, "vol_se", cfg.se_vol),
                        (5, "vol_voice", cfg.voice_vol),
                        (9, "vol_sys", cfg.sys_vol),
                        (11, "vol_sys_voice", cfg.sys_vol),
                    ];
                    for (idx, k, v) in sl_map {
                        if let Some(b) = sec.get(idx) {
                            push_btn!(&mut out, b, k.into(), ConfigControlKind::Slider, true, v, true);
                        }
                    }
                    let test_map = [(2usize, 0usize), (4, 1), (6, 2), (10, 3), (12, 3)];
                    for (idx, ti) in test_map {
                        if let Some(b) = sec.get(idx) {
                            push_btn!(&mut out, b, format!("snd_test_{ti}"), ConfigControlKind::TestButton { test_idx: ti }, true, 0.0, false);
                        }
                    }
                    for ci in 13..sec.len() {
                        let k = format!("snd_chk_{ci}");
                        let active = get_opt(&k, 0) != 0;
                        push_btn!(&mut out, &sec[ci], k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
                if let Some(sec) = ui.config_sections.get(14) {
                    if let Some(b) = sec.first() {
                        push_btn!(&mut out, b, "voice_speed".into(), ConfigControlKind::Slider, true, cfg.voice_speed, true);
                    }
                    for ci in 1..4.min(sec.len()) {
                        let k = format!("snd_vchk_{ci}");
                        let active = get_opt(&k, 0) != 0;
                        push_btn!(&mut out, &sec[ci], k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                    if let Some(b) = sec.get(4) {
                        push_btn!(&mut out, b, "snd_test_char_voice".into(), ConfigControlKind::CharVoiceTest, true, 0.0, false);
                    }
                    let char_en = cfg
                        .char_voice_enabled
                        .get(&self.cfg_voice_tab)
                        .copied()
                        .unwrap_or(true);
                    if let Some(b0) = sec.get(5) {
                        push_btn!(&mut out, b0, "char_voice_on".into(), ConfigControlKind::CharVoiceToggle { enabled: true }, char_en, 0.0, false);
                    }
                    if let Some(b1) = sec.get(6) {
                        push_btn!(&mut out, b1, "char_voice_off".into(), ConfigControlKind::CharVoiceToggle { enabled: false }, !char_en, 0.0, false);
                    }
                    if let Some(b) = sec.get(7) {
                        if b.slider_width > 0 && b.anim_normal >= 0 {
                            let cvol = cfg.char_voice_vol.get(&self.cfg_voice_tab).copied().unwrap_or(1.0);
                            push_btn!(&mut out, b, "vol_char".into(), ConfigControlKind::CharVoiceSlider, true, cvol, true);
                        }
                    }
                }
                // Character Voice Tabs (button.dat cat[36])
                for (ti, b) in ui.voice_tab_buttons.iter().enumerate() {
                    if b.anim_normal < 0 && b.anim_off < 0 {
                        continue;
                    }
                    push_btn!(
                        &mut out,
                        b,
                        format!("voice_tab_{ti}"),
                        ConfigControlKind::VoiceTab { tab_idx: ti },
                        self.cfg_voice_tab == ti,
                        0.0,
                        false
                    );
                }
                // System Voice Selector Portrait Cards (button.dat cat[39])
                for (vi, b) in ui.system_voice_buttons.iter().enumerate() {
                    if b.anim_normal < 0 && b.anim_off < 0 {
                        continue;
                    }
                    push_btn!(
                        &mut out,
                        b,
                        format!("sys_voice_{vi}"),
                        ConfigControlKind::SystemVoice { voice_idx: vi },
                        cfg.system_voice_idx == vi,
                        0.0,
                        false
                    );
                }
            }
            5 => {
                // KEYBOARD Tab: sec 17
                if let Some(sec) = ui.config_sections.get(17) {
                    if let Some(last) = sec.last() {
                        if last.anim_off >= 0 {
                            let active = get_opt("kb_numpad_dir", 0) != 0;
                            push_btn!(&mut out, last, "kb_numpad_dir".into(), ConfigControlKind::Checkbox, active, 0.0, false);
                        }
                    }
                }
            }
            6 => {
                // MOUSE Tab: sec 18
                push_radio_group!(&mut out, 18, "mouse_wheel_spd", 0, 3, 1);
                if let Some(sec) = ui.config_sections.get(18) {
                    for ci in 3..6.min(sec.len()) {
                        let k = format!("mouse_chk_{ci}");
                        let active = get_opt(&k, 0) != 0;
                        push_btn!(&mut out, &sec[ci], k, ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
                push_radio_group!(&mut out, 18, "mouse_cursor_type", 6, 5, 0);
                // Indices 11..19 are Command assignment slots rendered via Command.spm (not Config.spm[0].).
            }
            7 => {
                // TOUCH PANEL Tab: sec 19
                // Checkbox label in Config.spm is "ジェスチャーを使用しない" (Disable gestures):
                // Unchecked (0) means touch gestures are enabled.
                if let Some(sec) = ui.config_sections.get(19) {
                    if let Some(b) = sec.first() {
                        let active = get_opt("touch_gesture_disable", 0) != 0;
                        push_btn!(&mut out, b, "touch_gesture_disable".into(), ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
            }
            8 => {
                // GAMEPAD Tab: sec 20
                // Checkbox label is "ゲームパッドを使用しない" (Disable gamepad): UNCHECKED (0) by default.
                if let Some(sec) = ui.config_sections.get(20) {
                    if let Some(b) = sec.first() {
                        let active = get_opt("gamepad_disable", 0) != 0;
                        push_btn!(&mut out, b, "gamepad_disable".into(), ConfigControlKind::Checkbox, active, 0.0, false);
                    }
                }
            }
            _ => {}
        }

        // Append extra buttons from buttonex.dat matching this config tab (e.g. "Pesan Keluar" on ADV tab.)
        for (bi, bx) in ui.button_ex.iter().enumerate() {
            if bx.config_tab != tab as i32 {
                continue;
            }
            let cur_val = self
                .persistent
                .system_flags
                .get(&bx.sys_flg)
                .copied()
                .unwrap_or(bx.default_val);
            let active = cur_val == bx.flg_val;
            let as_btn = nexas_assets::UiButtonDef {
                x: bx.x,
                y: bx.y,
                slider_width: bx.slider_width,
                anim_normal: bx.anim_normal,
                anim_off: bx.anim_off,
                anim_cursor: bx.anim_cursor,
                help: bx.help.clone(),
            };
            push_btn!(
                &mut out,
                &as_btn,
                format!("bex_{bi}"),
                ConfigControlKind::ButtonEx {
                    sys_flg: bx.sys_flg,
                    flg_val: bx.flg_val,
                },
                active,
                0.0,
                false
            );
        }

        // Append native language buttons from buttonlanguage.dat (Config/buttonlanguage.def)
        for (li, bl) in ui.button_language.iter().enumerate() {
            if bl.config_tab != tab as i32 {
                continue;
            }
            let cur_lang = if bl.slt_type == 0 {
                cfg.ui_language.max(1)
            } else {
                cfg.script_language.max(1)
            };
            let active = cur_lang == bl.lang_id;
            let as_btn = nexas_assets::UiButtonDef {
                x: bl.x,
                y: bl.y,
                slider_width: bl.slider_width,
                anim_normal: bl.anim_normal,
                anim_off: bl.anim_off,
                anim_cursor: bl.anim_cursor,
                help: bl.help.clone(),
            };
            push_btn!(
                &mut out,
                &as_btn,
                format!("blang_{li}"),
                ConfigControlKind::Language {
                    slt_type: bl.slt_type,
                    lang_id: bl.lang_id,
                },
                active,
                0.0,
                false
            );
        }

        out
    }

    fn apply_config_slider(&mut self, key: &str, t: f32) {
        let t = t.clamp(0.0, 1.0);
        let cfg = &mut self.persistent.config;
        match key {
            "window_alpha" => cfg.window_alpha = (t * 32.0).round() as i32,
            "text_speed" => cfg.text_speed = (t * 32.0).round() as i32,
            "auto_speed" => cfg.auto_speed = (t * 32.0).round() as i32,
            "skip_speed" => cfg.skip_speed = t,
            "effect_speed" => cfg.effect_speed = t,
            "voice_speed" => cfg.voice_speed = t,
            "vol_master" => cfg.master_vol = t,
            "vol_bgm" => cfg.bgm_vol = t,
            "vol_se" => cfg.se_vol = t,
            "vol_voice" | "vol_char" => cfg.voice_vol = t,
            "vol_sys" | "vol_sys_voice" => cfg.sys_vol = t,
            other => {
                cfg.option_flags
                    .insert(other.to_owned(), (t * 100.0).round() as i32);
            }
        }
        self.sync_audio_volumes();
        self.saves.save_global(&self.persistent);
    }

    fn handle_config_control_click(&mut self, item: &ConfigControlItem, vx: f32) {
        match item.kind {
            ConfigControlKind::Slider => {
                let t = ((vx - item.x) / item.slider_w.max(1.0)).clamp(0.0, 1.0);
                self.apply_config_slider(&item.key, t);
            }
            ConfigControlKind::Radio { group_val } => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.persistent
                    .config
                    .option_flags
                    .insert(item.key.clone(), group_val);
                match item.key.as_str() {
                    "adv_already_icon" => self.persistent.config.show_already_icon = group_val != 0,
                    "adv_wait_icon" => self.persistent.config.show_wait_icon = group_val != 0,
                    "adv_msg_line" => self.persistent.config.show_msg_line = group_val != 0,
                    "sys_help_chip" => self.persistent.config.show_help_chip = group_val != 0,
                    "msg_skip_mode" => self.persistent.config.skip_all_text = group_val != 0,
                    _ => {}
                }
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::Checkbox => {
                self.play_system_se(SYSTEMSE_SELECT);
                let next = if item.active { 0 } else { 1 };
                self.persistent
                    .config
                    .option_flags
                    .insert(item.key.clone(), next);
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::ButtonEx { sys_flg, flg_val } => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.persistent.system_flags.insert(sys_flg, flg_val);
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::Language { slt_type, lang_id } => {
                self.play_system_se(SYSTEMSE_SELECT);
                let lid = lang_id.max(1);
                if slt_type == 0 {
                    if self.persistent.config.ui_language != lid {
                        self.persistent.config.ui_language = lid;
                        self.pending_ui_language_reload = Some(lid);
                        self.saves.save_global(&self.persistent);
                    }
                } else {
                    self.persistent.config.script_language = lid;
                    self.saves.save_global(&self.persistent);
                }
            }
            ConfigControlKind::TestButton { test_idx } => {
                match test_idx {
                    0 => {
                        if !self.db.bgms.is_empty() {
                            self.play_bgm_by_no(0, 100, 0, 100);
                        }
                    }
                    1 => self.play_system_se(SYSTEMSE_SELECT),
                    2 => {
                        if let Some(f) = self.db.system_voice_files.first().cloned() {
                            if let Some(dec) = self.load_decoded_audio(&f) {
                                if let Ok(mut a) = self.audio.lock() {
                                    a.play_voice_ex(dec, 100, false);
                                }
                            }
                        } else {
                            self.play_system_se(SYSTEMSE_CURSOR);
                        }
                    }
                    _ => self.play_system_se(SYSTEMSE_SELECT),
                }
            }
            ConfigControlKind::FontCycle { delta } => {
                self.play_system_se(SYSTEMSE_SELECT);
                let cur = self.persistent.config.font_index as i32;
                let next = (cur + delta).rem_euclid(8) as usize;
                self.persistent.config.font_index = next;
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::FontColorDropdown => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.cfg_font_color_open = !self.cfg_font_color_open;
            }
            ConfigControlKind::VoiceTab { tab_idx } => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.cfg_voice_tab = tab_idx;
            }
            ConfigControlKind::SystemVoice { voice_idx } => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.persistent.config.system_voice_idx = voice_idx;
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::CharVoiceTest => {
                if let Some(f) = self.db.system_voice_files.get(self.cfg_voice_tab).or_else(|| self.db.system_voice_files.first()).cloned() {
                    if let Some(dec) = self.load_decoded_audio(&f) {
                        if let Ok(mut a) = self.audio.lock() {
                            a.play_voice_ex(dec, 100, false);
                        }
                    }
                } else {
                    self.play_system_se(SYSTEMSE_SELECT);
                }
            }
            ConfigControlKind::CharVoiceToggle { enabled } => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.persistent
                    .config
                    .char_voice_enabled
                    .insert(self.cfg_voice_tab, enabled);
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::CharVoiceSlider => {
                let t = ((vx - item.x) / item.slider_w.max(1.0)).clamp(0.0, 1.0);
                self.persistent
                    .config
                    .char_voice_vol
                    .insert(self.cfg_voice_tab, t);
                self.saves.save_global(&self.persistent);
            }
            ConfigControlKind::StaticButton => {
                self.play_system_se(SYSTEMSE_CURSOR);
            }
        }
    }

    pub fn config_opt(&self, key: &str, default_val: i32) -> i32 {
        self.persistent
            .config
            .option_flags
            .get(key)
            .copied()
            .unwrap_or(default_val)
    }

    pub fn confirm_enabled(&self, idx: usize) -> bool {
        self.config_opt(&format!("disp_confirm_{idx}"), 1) != 0
    }

    pub fn check_win_anim(&self, idx: usize) -> i32 {
        self.db.ui.check_win_anim_for_canonical(idx)
    }

    pub fn is_stand_eye_blink_enabled(&self) -> bool {
        self.config_opt("adv_stand_0", 1) != 0
    }

    pub fn touch_gestures_enabled(&self) -> bool {
        // Strict Cursor Mode isolation: when Cursor Mode is enabled, ALL touchscreen gestures are disabled.
        !self.persistent.config.cursor_mode && self.config_opt("touch_gesture_disable", 0) == 0
    }

    pub fn effective_mouse_cmd(&self, slot: usize) -> i32 {
        self.persistent
            .config
            .mouse_cmds
            .get(slot)
            .copied()
            .unwrap_or_else(|| self.db.ui.default_mouse_cmds.get(slot).copied().unwrap_or(0))
    }

    pub fn effective_touch_cmd(&self, slot: usize) -> i32 {
        self.persistent
            .config
            .touch_cmds
            .get(slot)
            .copied()
            .unwrap_or_else(|| self.db.ui.default_touch_cmds.get(slot).copied().unwrap_or(0))
    }

    pub fn effective_gamepad_cmd(&self, slot: usize) -> i32 {
        self.persistent
            .config
            .gamepad_cmds
            .get(slot)
            .copied()
            .unwrap_or_else(|| self.db.ui.default_gamepad_cmds.get(slot).copied().unwrap_or(0))
    }

    pub fn effective_keyboard_cmd(&self, key_idx: usize) -> i32 {
        self.persistent
            .config
            .keyboard_cmds
            .get(key_idx)
            .copied()
            .unwrap_or_else(|| self.db.ui.default_keyboard_cmds.get(key_idx).copied().unwrap_or(0))
    }

    /// Execute a native NeXAS command action identified by its 1-based `Command.spm` anim index
    /// (`Config/commandanimeno.h`: 1=CloseWindow, 2=PlayVoice, 3=JumpBack, 4=BackLog, 5=Auto,
    /// 6=Skip, 7=SkipMode, 8=AllSkip, 9=AllSkipMode, 10=JumpNext, 11=Save, 12=Load, 13=QuickSave,
    /// 14=QuickLoad, 15=Config, 16=Title, 20=Exit, 23=LeftClick, 24=WheelClick, 25=RightClick).
    pub fn trigger_command_anim(&mut self, cmd_anim: i32, metrics: &mut dyn AssetMetrics) -> bool {
        if cmd_anim <= 0 || cmd_anim == 28 {
            return false;
        }
        match cmd_anim {
            1 => {
                if self.overlay == OverlayState::None
                    && self.menu_enabled
                    && self.input_enabled
                    && !self.is_movie_blocking()
                    && self.message.window_open
                {
                    self.message.window_hidden_by_user = !self.message.window_hidden_by_user;
                    self.play_system_se(SYSTEMSE_SELECT);
                    true
                } else {
                    false
                }
            }
            2 => {
                if !self.menu_enabled || !self.input_enabled || self.is_movie_blocking() || !self.message.window_open {
                    return false;
                }
                let vid = self.message.parsed.voice_id.clone();
                if !vid.is_empty() {
                    self.play_voice_file(&vid);
                    true
                } else {
                    false
                }
            }
            3 | 4 => {
                if self.overlay == OverlayState::None
                    && self.is_adv_menu_allowed()
                    && !self.backlog.is_empty()
                {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.overlay = OverlayState::BackLog { scroll: 0 };
                    true
                } else if matches!(self.overlay, OverlayState::BackLog { .. }) {
                    self.on_right_click(metrics);
                    true
                } else {
                    false
                }
            }
            5 => {
                if self.overlay == OverlayState::None
                    && self.is_adv_menu_allowed()
                    && self.message.window_open
                {
                    self.auto_mode = !self.auto_mode;
                    self.skip_mode = false;
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.show_info_message(
                        if self.auto_mode { "オートモード開始" } else { "オートモード解除" },
                        InfoMsgKind::Normal,
                    );
                    true
                } else {
                    false
                }
            }
            6 | 7 | 8 | 9 => {
                if self.overlay == OverlayState::None && self.is_adv_menu_allowed() {
                    self.skip_mode = !self.skip_mode;
                    self.auto_mode = false;
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.show_info_message(
                        if self.skip_mode { "スキップモード開始" } else { "スキップモード解除" },
                        InfoMsgKind::Normal,
                    );
                    true
                } else {
                    false
                }
            }
            10 => {
                if self.overlay == OverlayState::None && self.is_adv_menu_allowed() {
                    self.skip_mode = true;
                    self.auto_mode = false;
                    self.play_system_se(SYSTEMSE_SELECT);
                    true
                } else {
                    false
                }
            }
            11 => {
                if self.save_enabled && self.is_adv_menu_allowed() {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.overlay = OverlayState::SaveMenu {
                        page: 0,
                        tool_mode: SaveToolMode::Normal,
                        move_src: None,
                    };
                    true
                } else {
                    false
                }
            }
            12 => {
                if self.is_adv_menu_allowed() {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.overlay = OverlayState::LoadMenu {
                        page: 0,
                        tool_mode: SaveToolMode::Normal,
                        move_src: None,
                    };
                    true
                } else {
                    false
                }
            }
            13 => {
                if self.save_enabled && self.is_adv_menu_allowed() {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.pending_save_slot = Some(144);
                    true
                } else {
                    false
                }
            }
            14 => {
                if self.is_adv_menu_allowed() && self.saves.has_slot(144) {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.load_from_slot(144);
                    true
                } else {
                    false
                }
            }
            15 => {
                if matches!(self.overlay, OverlayState::ConfigMenu { .. }) {
                    self.play_system_se(SYSTEMSE_CANCEL);
                    self.overlay = OverlayState::None;
                    true
                } else if self.is_adv_menu_allowed() {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.overlay = OverlayState::ConfigMenu { tab: 0 };
                    true
                } else {
                    false
                }
            }
            16 => {
                if self.return_title_enabled && self.is_adv_menu_allowed() {
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.overlay = OverlayState::CheckWindow {
                        anim_idx: self.check_win_anim(12),
                        prompt: "Return to Title Screen?".into(),
                        action: CheckWindowAction::ReturnTitle,
                    };
                    true
                } else {
                    false
                }
            }
            20 => {
                if !self.input_enabled || self.is_movie_blocking() {
                    return false;
                }
                self.play_system_se(SYSTEMSE_SELECT);
                self.overlay = OverlayState::CheckWindow {
                    anim_idx: self.check_win_anim(13),
                    prompt: "Exit game?".into(),
                    action: CheckWindowAction::ExitGame,
                };
                true
            }
            23 => {
                self.on_left_click(self.mouse_x, self.mouse_y, metrics);
                true
            }
            24 => {
                if self.overlay == OverlayState::None && self.is_adv_menu_allowed() {
                    self.skip_mode = !self.skip_mode;
                    self.auto_mode = false;
                    true
                } else {
                    false
                }
            }
            25 => {
                self.on_right_click(metrics);
                true
            }
            _ => false,
        }
    }

    /// Begin 1-finger Touch Hold (`長押し`):
    /// - In Save/Load menu over a slot: toggles Save Data Protection immediately (returns false -> no HUD).
    /// - Otherwise (when touch gestures are enabled and not blocked on text/movie): opens the
    ///   4-way Radial Gesture HUD (`Up / Down / Left / Right`) centered at the touch point so the
    ///   user can drag to pick Config / BackLog / Skip / Auto (or their custom Config bindings.).
    pub fn on_touch_hold_begin(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> bool {
        if self.persistent.config.cursor_mode {
            self.touch_hold_hud.active = false;
            self.touch_hold_hud.selected_dir = None;
            return false;
        }
        self.on_mouse_move(vx, vy, metrics);
        if let OverlayState::SaveMenu { page, .. } | OverlayState::LoadMenu { page, .. } = self.overlay.clone() {
            let per_page = self.db.ui.save_slot_count.clamp(1, 12) as usize;
            let rects = self.save_slot_rects(per_page);
            for (i, (rx, ry, rw, rh)) in rects.into_iter().enumerate() {
                if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    let slot = page * per_page + i;
                    if let Some(prot) = self.saves.toggle_protect_slot(slot) {
                        self.play_system_se(SYSTEMSE_SELECT);
                        self.show_info_message(
                            if prot {
                                format!("No.{}を保護しました", slot + 1)
                            } else {
                                format!("No.{}の保護を解除しました", slot + 1)
                            },
                            InfoMsgKind::Normal,
                        );
                        return false;
                    }
                }
            }
        }
        if !self.touch_gestures_enabled()
            || self.overlay != OverlayState::None
            || !self.is_adv_menu_allowed()
        {
            return false;
        }
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let pad = (sh * 0.22).clamp(150.0, 240.0);
        let ox = vx.clamp(pad, (sw - pad).max(pad));
        let oy = vy.clamp(pad, (sh - pad).max(pad));
        self.touch_hold_hud = TouchHoldHudState {
            active: true,
            origin_x: ox,
            origin_y: oy,
            cur_x: ox,
            cur_y: oy,
            selected_dir: None,
        };
        self.play_system_se(SYSTEMSE_CURSOR);
        true
    }

    /// Update 4-way Radial Gesture HUD drag direction live while finger stays held down.
    pub fn on_touch_hold_move(&mut self, vx: f32, vy: f32) {
        if !self.touch_hold_hud.active {
            return;
        }
        self.touch_hold_hud.cur_x = vx;
        self.touch_hold_hud.cur_y = vy;
        let dx = vx - self.touch_hold_hud.origin_x;
        let dy = vy - self.touch_hold_hud.origin_y;
        let deadzone = (self.db.screen_height as f32 * 0.055).clamp(38.0, 66.0);
        let dist = (dx * dx + dy * dy).sqrt();
        let next_dir = if dist < deadzone {
            None
        } else if dy.abs() >= dx.abs() {
            Some(if dy < 0.0 { 0 } else { 1 }) // 0=Up (Config), 1=Down (BackLog)
        } else {
            Some(if dx < 0.0 { 2 } else { 3 }) // 2=Left (Skip), 3=Right (Auto)
        };
        if next_dir != self.touch_hold_hud.selected_dir {
            self.touch_hold_hud.selected_dir = next_dir;
            if next_dir.is_some() {
                self.play_system_se(SYSTEMSE_CURSOR);
            }
        }
    }

    /// Commit the selected 4-way Radial Gesture HUD direction on finger release (or cancel if center).
    pub fn on_touch_hold_end(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> bool {
        if !self.touch_hold_hud.active {
            return false;
        }
        self.on_touch_hold_move(vx, vy);
        let chosen = self.touch_hold_hud.selected_dir;
        self.touch_hold_hud.active = false;
        self.touch_hold_hud.selected_dir = None;
        if let Some(dir) = chosen {
            self.play_system_se(SYSTEMSE_SELECT);
            self.handle_touch_gesture(dir, metrics)
        } else {
            false
        }
    }

    pub fn on_touch_hold_cancel(&mut self) {
        self.touch_hold_hud.active = false;
        self.touch_hold_hud.selected_dir = None;
    }

    pub fn on_touch_hold(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) {
        self.on_touch_hold_begin(vx, vy, metrics);
    }

    /// Dispatch a native NeXAS Touch Panel gesture (`0=FlickUp, 1=FlickDown, 2=FlickLeft,
    /// 3=FlickRight, 4=PressAndTap, 5=PinchIn, 6=PinchOut, 7=RotateRight, 8=RotateLeft,
    /// 9=MultiTap`), honoring `Config -> TOUCH PANEL` bindings and `"ジェスチャーを使用しない"`.
    pub fn handle_touch_gesture(&mut self, gesture_slot: usize, metrics: &mut dyn AssetMetrics) -> bool {
        if self.persistent.config.cursor_mode || !self.touch_gestures_enabled() || gesture_slot >= 10 {
            return false;
        }
        let cmd = self.effective_touch_cmd(gesture_slot);
        self.trigger_command_anim(cmd, metrics)
    }

    pub fn show_info_message(&mut self, msg: impl Into<String>, kind: InfoMsgKind) {
        if kind != InfoMsgKind::Error && self.config_opt("sys_infomsg", 1) == 0 {
            return;
        }
        let text = msg.into();
        if text.is_empty() {
            return;
        }
        self.info_message = text;
        self.info_message_kind = kind;
        self.info_message_timer_ms = 2600.0;
    }

    pub fn has_any_extra_unlocked(&self) -> bool {
        if !self.persistent.consta_posts.is_empty() || !self.persistent.replay_flags.is_empty() {
            return true;
        }
        if self.db.cg_mode_full.iter().any(|e| self.is_cg_entry_unlocked(e)) {
            return true;
        }
        if self.db.music_mode_bgms.iter().any(|&b| self.is_bgm_unlocked(b)) {
            return true;
        }
        false
    }

    pub fn is_cg_entry_unlocked(&self, entry: &nexas_assets::CgModeEntry) -> bool {
        if entry.sys_flg >= 0 && self.persistent.system_flags.get(&entry.sys_flg).copied().unwrap_or(0) != 0 {
            return true;
        }
        entry
            .visual_nos
            .iter()
            .any(|v| self.persistent.cg_flags.get(v).copied().unwrap_or(0) != 0)
    }

    pub fn is_bgm_unlocked(&self, bgm_no: i32) -> bool {
        self.persistent.bgm_flags.get(&bgm_no).copied().unwrap_or(0) != 0
    }

    pub fn consta_visible_posts(&self, from_extra: bool) -> Vec<&nexas_assets::InstaPostDef> {
        let active_ids: &[String] = if from_extra || self.consta_session_posts.is_empty() {
            &self.persistent.consta_posts
        } else {
            &self.consta_session_posts
        };
        let mut out = Vec::new();
        for id in active_ids.iter().rev() {
            if let Some(p) = self.db.insta_posts.iter().find(|p| p.post_id.eq_ignore_ascii_case(id)) {
                out.push(p);
            }
        }
        out
    }

    pub fn is_consta_post_unlocked(&self, post_id: &str) -> bool {
        self.persistent
            .consta_posts
            .iter()
            .any(|id| id.eq_ignore_ascii_case(post_id))
            || self
                .consta_session_posts
                .iter()
                .any(|id| id.eq_ignore_ascii_case(post_id))
            || self
                .persistent
                .consta_read_posts
                .iter()
                .any(|id| id.eq_ignore_ascii_case(post_id))
    }

    /// Ordered Constagram archive list for ExtraMode 3x3 grid (`instamode.dat` order, filtered by heroine + feed/story).
    pub fn extra_consta_entries(
        &self,
        char_tab: usize,
        story_mode: bool,
    ) -> Vec<&nexas_assets::InstaPostDef> {
        let target_cid = char_tab as i32;
        let mut out: Vec<&nexas_assets::InstaPostDef> = Vec::new();
        if !self.db.insta_mode_ids.is_empty() {
            for id in &self.db.insta_mode_ids {
                if let Some(p) = self
                    .db
                    .insta_posts
                    .iter()
                    .find(|p| p.post_id.eq_ignore_ascii_case(id))
                {
                    if p.char_id == target_cid && p.is_story == story_mode {
                        out.push(p);
                    }
                }
            }
        }
        if out.is_empty() {
            for p in &self.db.insta_posts {
                if p.char_id == target_cid && p.is_story == story_mode {
                    out.push(p);
                }
            }
        }
        out
    }

    pub fn consta_feed_posts(&self, from_extra: bool) -> Vec<&nexas_assets::InstaPostDef> {
        if from_extra && self.consta_story_char_idx >= 0 {
            return self
                .extra_consta_entries(self.consta_story_char_idx as usize, false)
                .into_iter()
                .filter(|p| self.is_consta_post_unlocked(&p.post_id))
                .collect();
        }
        let all = self.consta_visible_posts(from_extra);
        let feeds: Vec<_> = all.iter().copied().filter(|p| !p.is_story).collect();
        if feeds.is_empty() {
            all
        } else {
            feeds
        }
    }

    pub fn consta_story_posts(
        &self,
        from_extra: bool,
        char_filter: i32,
    ) -> Vec<&nexas_assets::InstaPostDef> {
        if from_extra && char_filter >= 0 {
            return self
                .extra_consta_entries(char_filter as usize, true)
                .into_iter()
                .filter(|p| self.is_consta_post_unlocked(&p.post_id))
                .collect();
        }
        self.consta_visible_posts(from_extra)
            .into_iter()
            .filter(|p| p.is_story && (char_filter < 0 || p.char_id == char_filter))
            .collect()
    }

    /// Returns `(char_id, has_unread)` for heroines who have unlocked Story (`cs*`) posts.
    pub fn consta_available_story_chars(&self, from_extra: bool) -> Vec<(i32, bool)> {
        let stories = self.consta_story_posts(from_extra, -1);
        let mut out = Vec::new();
        for cid in 0..3i32 {
            let mut has_any = false;
            let mut has_unread = false;
            for p in &stories {
                if p.char_id == cid {
                    has_any = true;
                    if !self.persistent.consta_read_posts.contains(&p.post_id) {
                        has_unread = true;
                    }
                }
            }
            if has_any {
                out.push((cid, has_unread));
            }
        }
        out
    }

    pub fn consta_has_unread(&self) -> bool {
        let active_ids: &[String] = if self.consta_session_posts.is_empty() {
            &self.persistent.consta_posts
        } else {
            &self.consta_session_posts
        };
        active_ids
            .iter()
            .any(|id| !self.persistent.consta_read_posts.contains(id))
    }

    /// ConstaIcon HUD position from the bottom-right margin of the viewport.
    /// BOTTOM-RIGHT `(1776, 966)` on 1920x1080 (size 74x74), cleanly scaled for any virtual resolution.
    /// ONLY visible during active ADV gameplay when the message window is open (NEVER on Title,
    /// Loading, Next Episode Preview, SelectMenu, or Fullscreen Movies.).
    pub fn consta_icon_rect(&self, metrics: &mut dyn AssetMetrics) -> Option<(f32, f32, f32, f32)> {
        if self.overlay != OverlayState::None
            || !self.consta_enabled
            || self.db.insta_posts.is_empty()
            || self.select_btn.active
            || self.waiting_choice
            || self.fullscreen_movie.active
            || !self.message.window_open
            || self.message.window_hidden_by_user
        {
            return None;
        }
        let spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::ConstaIcon);
        let anim = if self.consta_has_unread() { 1 } else { 0 };
        let bb = metrics.spm_bounds(&spm, anim, -1);
        let w = if bb.width() > 0 { bb.width() as f32 } else { 74.0 };
        let h = if bb.height() > 0 { bb.height() as f32 } else { 74.0 };
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let scale = (sh / 1080.0).max(0.5);
        Some((sw - 144.0 * scale, sh - 114.0 * scale, w, h))
    }

    fn open_constagram_menu(&mut self, from_extra: bool) {
        let posts: Vec<String> = self
            .consta_feed_posts(from_extra)
            .into_iter()
            .map(|p| p.post_id.clone())
            .collect();
        if let Some(first_id) = posts.first() {
            self.persistent.consta_read_posts.insert(first_id.clone());
            self.saves.save_global(&self.persistent);
        }
        self.consta_story_char_idx = -1;
        self.overlay = OverlayState::ConstagramMenu {
            post_idx: 0,
            story_mode: false,
            from_extra,
        };
    }

    fn process_message_inline_events(&mut self, flush_all: bool) {
        let revealed = self.message.revealed_chars.floor().max(0.0) as usize;
        let mut char_cursor = 0usize;
        let tok_count = self.message.parsed.tokens.len();
        let mut idx = 0usize;
        let mut first_voice_seen = false;
        while idx < tok_count {
            let tok_chars = self.message.parsed.tokens[idx].char_count();
            let kind = self.message.parsed.tokens[idx].kind;
            if kind == MsgTokenKind::Voice && !first_voice_seen {
                first_voice_seen = true;
                if idx < self.message.next_event_token_idx {
                    char_cursor += tok_chars;
                    idx += 1;
                    continue;
                }
                // First voice was already started in set_message(); advance cursor past it
                self.message.next_event_token_idx = idx + 1;
                idx += 1;
                continue;
            }
            if idx < self.message.next_event_token_idx {
                char_cursor += tok_chars;
                idx += 1;
                continue;
            }
            if !flush_all && char_cursor > revealed {
                break;
            }
            match kind {
                MsgTokenKind::Text | MsgTokenKind::Ruby | MsgTokenKind::Newline | MsgTokenKind::BoldToggle => {
                    char_cursor += tok_chars;
                    idx += 1;
                }
                MsgTokenKind::PauseMs => {
                    let ms = self.message.parsed.tokens[idx].pause_ms as f32;
                    self.message.next_event_token_idx = idx + 1;
                    idx += 1;
                    if !flush_all && ms > 0.0 && !self.message.instant_reveal_active {
                        self.message.pause_timer_ms = ms;
                        self.message.revealed_chars = char_cursor as f32;
                        break;
                    }
                }
                MsgTokenKind::WaitClick | MsgTokenKind::PageBreak => {
                    self.message.next_event_token_idx = idx + 1;
                    idx += 1;
                    if !flush_all && !self.message.instant_reveal_active {
                        self.message.mid_wait_click = true;
                        self.message.mid_wait_is_page = kind == MsgTokenKind::PageBreak;
                        self.message.revealed_chars = char_cursor as f32;
                        break;
                    }
                }
                MsgTokenKind::InstantOn => {
                    self.message.next_event_token_idx = idx + 1;
                    idx += 1;
                    self.message.instant_reveal_active = true;
                }
                MsgTokenKind::Voice => {
                    let vid = self.message.parsed.tokens[idx].text.clone();
                    self.message.next_event_token_idx = idx + 1;
                    idx += 1;
                    if !flush_all && !vid.is_empty() {
                        self.play_voice_file(&vid);
                    }
                }
                MsgTokenKind::StandExpr => {
                    let sname = self.message.parsed.tokens[idx].text.clone();
                    self.message.next_event_token_idx = idx + 1;
                    idx += 1;
                    self.apply_inline_stand_expr(&sname);
                }
            }
        }
    }

    fn apply_inline_stand_expr(&mut self, stand_name: &str) {
        if stand_name.is_empty() {
            return;
        }
        let found = self
            .db
            .stands
            .iter()
            .enumerate()
            .find(|(_, s)| s.stand_name.eq_ignore_ascii_case(stand_name))
            .map(|(i, s)| (i as i32, s.clone()));
        let Some((sno, def)) = found else {
            return;
        };
        if !def.face_file.is_empty() {
            let cand = format!("{}{}", self.db.ui.face_prefix, def.face_file);
            self.message.face_file = if self.vfs.read_image(&cand).is_some() {
                cand
            } else {
                def.face_file.clone()
            };
        }
        self.message.stand_no = sno;
        if !def.spm_file.is_empty() {
            let target_char = if def.char_no >= 0 {
                def.char_no
            } else {
                self.message.char_no
            };
            if target_char >= 0 {
                for st in self.stands.values_mut() {
                    if st.char_no == target_char && !st.delete_on_fade_end {
                        st.stand_no = sno;
                        st.spm_file = def.spm_file.clone();
                        st.anim_no = def.anim_no;
                        st.pat_no = def.pat_no;
                    }
                }
            }
        }
    }

    /// Compute the active hover HelpChip text AND fixed button anchor rect (NEVER follows mouse cursor.).
    fn compute_hovered_help(
        &self,
        vx: f32,
        vy: f32,
        metrics: &mut dyn AssetMetrics,
    ) -> Option<(String, (f32, f32, f32, f32))> {
        if !self.persistent.config.show_help_chip {
            return None;
        }
        if self.overlay == OverlayState::None {
            if self.control_bar_visible {
                let (_, _, btns) = self.control_bar_rects(metrics);
                for (_, rx, ry, rw, rh, _, _, help) in btns {
                    if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                        return Some((help, (rx, ry, rw, rh)));
                    }
                }
            }
            if self.save_bar_visible {
                let (_, btns) = self.save_bar_rects(metrics);
                for (_, rx, ry, rw, rh, _, _, help) in btns {
                    if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                        return Some((help, (rx, ry, rw, rh)));
                    }
                }
            }
            return None;
        }
        // Check bottom SystemBar in SystemMenu, SaveMenu, LoadMenu, ConfigMenu, BackLog
        if matches!(
            self.overlay,
            OverlayState::SystemMenu
                | OverlayState::SaveMenu { .. }
                | OverlayState::LoadMenu { .. }
                | OverlayState::ConfigMenu { .. }
                | OverlayState::BackLog { .. }
        ) {
            let (_, _, btns) = self.system_bar_rects(metrics);
            for (_, rx, ry, rw, rh, _, help) in btns {
                if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    return Some((help, (rx, ry, rw, rh)));
                }
            }
        }
        if matches!(
            self.overlay,
            OverlayState::SaveMenu { .. } | OverlayState::LoadMenu { .. }
        ) {
            let (_, tabs) = self.save_tab_rects(metrics);
            for (_, rx, ry, rw, rh, _, _, help) in tabs {
                if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    return Some((help, (rx, ry, rw, rh)));
                }
            }
        }
        if let OverlayState::ConfigMenu { tab } = self.overlay {
            for item in self.config_tab_controls(tab.min(8), metrics) {
                if !item.help.is_empty()
                    && vx >= item.rx
                    && vx <= item.rx + item.rw
                    && vy >= item.ry
                    && vy <= item.ry + item.rh
                {
                    return Some((item.help, (item.rx, item.ry, item.rw, item.rh)));
                }
            }
            let (_, tabs) = self.config_tab_rects(metrics);
            for (t_idx, rx, ry, rw, rh, _, _) in tabs {
                if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    if let Some(b) = self.db.ui.tab_bar_buttons.get(16 + t_idx) {
                        if !b.help.is_empty() {
                            return Some((b.help.clone(), (rx, ry, rw, rh)));
                        }
                    }
                }
            }
        }
        if matches!(self.overlay, OverlayState::ExtraMode { viewing_cg: None, .. })
            || matches!(self.overlay, OverlayState::ConstagramMenu { from_extra: true, .. })
        {
            for (_, rx, ry, rw, rh, _, _, help) in self.extra_mode_tab_rects(metrics) {
                if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    return Some((help, (rx, ry, rw, rh)));
                }
            }
            for (_, rx, ry, rw, rh, _, help) in self.extra_mode_ctrl_rects(metrics) {
                if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    return Some((help, (rx, ry, rw, rh)));
                }
            }
            let (_, _, sbtns) = self.sound_bar_rects(metrics);
            for (_, rx, ry, rw, rh, _, help) in sbtns {
                if !help.is_empty() && vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                    return Some((help, (rx, ry, rw, rh)));
                }
            }
        }
        None
    }

    /// Shared exact native PlayerNameMenu hit geometry `(fields[3], ok_rect, default_rect, title_rect, seiza_rects[12])`.
    pub fn player_name_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> (
        [(f32, f32, f32, f32); 3],
        (f32, f32, f32, f32),
        Option<(f32, f32, f32, f32)>,
        Option<(f32, f32, f32, f32)>,
        Vec<(usize, f32, f32, f32, f32)>,
    ) {
        let pn = &self.db.ui.player_name;
        let spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::PlayerName);
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;

        let mut fields = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 3];
        for i in 0..3 {
            let (bx, by) = pn.btn_pos[i];
            if bx >= 0 && by >= 0 {
                let bb = metrics.spm_bounds(&spm, 4 + i as i32, -1);
                let w = if bb.width() > 0 { bb.width() as f32 } else { 420.0 };
                let h = if bb.height() > 0 { bb.height() as f32 } else { 110.0 };
                fields[i] = (bx as f32, by as f32, w, h);
            } else {
                // Clean responsive fallback when playername.dat has no explicit SPM positions
                let fw = (sw * 0.24).clamp(260.0, 440.0);
                let fh = 96.0;
                fields[i] = (sw * 0.08 + i as f32 * (fw + 36.0), sh * 0.28, fw, fh);
            }
        }

        let ok_rect = if pn.btn_ok_pos.0 >= 0 && pn.btn_ok_pos.1 >= 0 {
            let bb = metrics.spm_bounds(&spm, 8, -1);
            let w = if bb.width() > 0 { bb.width() as f32 } else { 420.0 };
            let h = if bb.height() > 0 { bb.height() as f32 } else { 420.0 };
            (pn.btn_ok_pos.0 as f32, pn.btn_ok_pos.1 as f32, w, h)
        } else {
            (sw * 0.65, sh * 0.50, 320.0, 120.0)
        };

        let def_rect = if pn.btn_default_pos.0 >= 0 && pn.btn_default_pos.1 >= 0 {
            let bb = metrics.spm_bounds(&spm, 7, -1);
            let w = if bb.width() > 0 { bb.width() as f32 } else { 200.0 };
            let h = if bb.height() > 0 { bb.height() as f32 } else { 70.0 };
            Some((pn.btn_default_pos.0 as f32, pn.btn_default_pos.1 as f32, w, h))
        } else {
            None
        };

        let title_rect = if pn.btn_title_pos.0 >= 0 && pn.btn_title_pos.1 >= 0 {
            let bb = metrics.spm_bounds(&spm, 9, -1);
            let w = if bb.width() > 0 { bb.width() as f32 } else { 200.0 };
            let h = if bb.height() > 0 { bb.height() as f32 } else { 70.0 };
            Some((pn.btn_title_pos.0 as f32, pn.btn_title_pos.1 as f32, w, h))
        } else {
            None
        };

        // 2x6 zodiac grid anchored cleanly right below field 2 (Zodiak box), matching NameChangeSeiza.png (563x570)
        let mut seiza = Vec::new();
        if pn.has_seiza_dropdown {
            let (fx, fy, fw, fh) = fields[2];
            let gx = fx.min(sw - 580.0).max(20.0);
            let gy = (fy + fh + 6.0).min(sh - 580.0);
            let col_w = 275.0f32;
            let col_gap = 13.0f32;
            let row_h = 73.0f32;
            let row_step = 94.0f32;
            for i in 0..12 {
                let c = i % 2;
                let r = i / 2;
                seiza.push((
                    i,
                    gx + c as f32 * (col_w + col_gap),
                    gy + 11.0 + r as f32 * row_step,
                    col_w,
                    row_h,
                ));
            }
            let _ = fw;
        }

        (fields, ok_rect, def_rect, title_rect, seiza)
    }

    pub fn on_text_input(&mut self, text: &str) {
        let OverlayState::PlayerNameMenu { active_field, seiza_open } = self.overlay else {
            return;
        };
        if seiza_open || active_field >= 3 {
            return;
        }
        if active_field == 2 && self.db.ui.player_name.has_seiza_dropdown {
            return;
        }
        let max_len = self.db.ui.player_name.max_lens[active_field].max(1);
        for ch in text.chars() {
            if ch.is_control() {
                continue;
            }
            if self.player_names[active_field].chars().count() < max_len {
                self.player_names[active_field].push(ch);
                self.player_name_changed[active_field] =
                    self.player_names[active_field] != self.db.ui.player_name.defaults[active_field];
            }
        }
    }

    pub fn on_key_backspace(&mut self) {
        let OverlayState::PlayerNameMenu { active_field, seiza_open } = self.overlay else {
            return;
        };
        if seiza_open || active_field >= 3 {
            return;
        }
        if active_field == 2 && self.db.ui.player_name.has_seiza_dropdown {
            return;
        }
        self.player_names[active_field].pop();
        self.player_name_changed[active_field] =
            self.player_names[active_field] != self.db.ui.player_name.defaults[active_field];
    }

    pub fn on_key_tab(&mut self) {
        if let OverlayState::PlayerNameMenu { active_field, .. } = self.overlay {
            let next = (active_field + 1) % 3;
            self.overlay = OverlayState::PlayerNameMenu {
                active_field: next,
                seiza_open: false,
            };
        }
    }

    pub fn on_key_confirm(&mut self) {
        if let OverlayState::PlayerNameMenu { seiza_open, .. } = self.overlay {
            if seiza_open {
                self.overlay = OverlayState::PlayerNameMenu {
                    active_field: 2,
                    seiza_open: false,
                };
            } else {
                self.request_confirm_player_name();
            }
        }
    }

    pub fn apply_text_edit(&mut self, field: usize, new_val: &str) {
        if field >= 1000 {
            let slot = field - 1000;
            let cleaned: String = new_val
                .chars()
                .filter(|c| !c.is_control())
                .take(40)
                .collect();
            if self.saves.update_comment(slot, cleaned) {
                self.show_info_message(
                    format!("No.{}のコメントを変更しました", slot + 1),
                    InfoMsgKind::Normal,
                );
            }
            self.pending_text_edit = None;
            return;
        }
        if field >= 3 {
            return;
        }
        let max_len = self.db.ui.player_name.max_lens[field].max(1);
        let cleaned: String = new_val
            .chars()
            .filter(|c| !c.is_control())
            .take(max_len)
            .collect();
        if !cleaned.is_empty() {
            self.player_names[field] = cleaned;
            self.player_name_changed[field] =
                self.player_names[field] != self.db.ui.player_name.defaults[field];
        }
        self.pending_text_edit = None;
    }

    pub fn set_mouse_left_down(&mut self, down: bool) {
        self.mouse_left_down = down;
    }

    fn request_confirm_player_name(&mut self) {
        self.play_system_se(SYSTEMSE_SELECT);
        if !self.confirm_enabled(15) {
            self.confirm_player_name_menu();
            return;
        }
        // CheckWindow.spm[15] = ANIMENO_CHECKWINDOW_ENTER ("確認ウィンドウ（決定時）")
        let anim_idx = if self.db.ui.check_win_anims[15] >= 0 {
            self.db.ui.check_win_anims[15]
        } else {
            15
        };
        self.overlay = OverlayState::CheckWindow {
            anim_idx,
            prompt: "Confirm this name?".into(),
            action: CheckWindowAction::ConfirmPlayerName,
        };
    }

    fn confirm_player_name_menu(&mut self) {
        for i in 0..3 {
            if self.player_names[i].trim().is_empty() {
                self.player_names[i] = self.db.ui.player_name.defaults[i].clone();
            }
            self.player_name_changed[i] =
                self.player_names[i] != self.db.ui.player_name.defaults[i];
        }
        self.persistent.player_names = self.player_names.clone();
        self.persistent.player_name_changed = self.player_name_changed;
        self.saves.save_global(&self.persistent);
        self.play_system_se(SYSTEMSE_SELECT);
        self.overlay = OverlayState::None;
        self.pending_text_edit = None;
        self.val_int = 1; // protdef.h: 1 = OK confirmed
        self.val_is_str = false;
    }

    /// Shared exact native CheckWindow YES/NO hit rects and hover cursor anims.
    pub fn check_window_button_rects(&self, metrics: &mut dyn AssetMetrics) -> ((f32, f32, f32, f32), (f32, f32, f32, f32), i32, i32) {
        let ui = &self.db.ui;
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let cx = if ui.check_win_x > 0 { ui.check_win_x as f32 } else { sw * 0.5 };
        let cy = if ui.check_win_y > 0 { ui.check_win_y as f32 } else { sh * 0.5 };
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::CheckWindow);
        if ui.check_window_buttons.len() >= 2 {
            let b0 = &ui.check_window_buttons[0];
            let b1 = &ui.check_window_buttons[1];
            let a0 = if b0.anim_cursor >= 0 { b0.anim_cursor } else { b0.anim_normal };
            let a1 = if b1.anim_cursor >= 0 { b1.anim_cursor } else { b1.anim_normal };
            let bb0 = if a0 >= 0 { metrics.spm_bounds(&spm, a0, -1) } else { Default::default() };
            let bb1 = if a1 >= 0 { metrics.spm_bounds(&spm, a1, -1) } else { Default::default() };
            let r0 = if bb0.width() > 0 {
                (cx + b0.x as f32 + bb0.left as f32, cy + b0.y as f32 + bb0.top as f32, bb0.width() as f32, bb0.height() as f32)
            } else {
                (cx + b0.x as f32 - 80.0, cy + b0.y as f32 - 30.0, 160.0, 60.0)
            };
            let r1 = if bb1.width() > 0 {
                (cx + b1.x as f32 + bb1.left as f32, cy + b1.y as f32 + bb1.top as f32, bb1.width() as f32, bb1.height() as f32)
            } else {
                (cx + b1.x as f32 - 80.0, cy + b1.y as f32 - 30.0, 160.0, 60.0)
            };
            return (r0, r1, a0, a1);
        }
        ((cx - 210.0, cy + 28.0, 170.0, 56.0), (cx + 40.0, cy + 28.0, 170.0, 56.0), -1, -1)
    }

    pub fn check_window_has_checkbox(action: &CheckWindowAction) -> bool {
        !matches!(action, CheckWindowAction::ScriptCheck(_))
    }

    pub fn check_window_confirm_key(action: &CheckWindowAction) -> Option<usize> {
        match action {
            CheckWindowAction::SaveSlot(_) => Some(0),
            CheckWindowAction::LoadSlot(_) => Some(1),
            CheckWindowAction::QuickSave => Some(2),
            CheckWindowAction::QuickLoad => Some(3),
            CheckWindowAction::SwapSaveSlot(_, _) => Some(4),
            CheckWindowAction::DeleteSaveSlot(_) => Some(5),
            CheckWindowAction::ResetConfigPage(_) => Some(6),
            CheckWindowAction::ResetConfigAll => Some(7),
            CheckWindowAction::QuickJump(_) => Some(11),
            CheckWindowAction::ReturnTitle => Some(12),
            CheckWindowAction::ExitGame => Some(13),
            CheckWindowAction::ConfirmPlayerName => Some(15),
            _ => None,
        }
    }

    /// Exact native `"次回からは確認しない"` checkbox rect & draw metadata from `button.dat cat[13][2]`.
    /// Returns `(hit_x, hit_y, hit_w, hit_h, draw_x, draw_y, anim_on, anim_off, anim_cursor)`.
    pub fn check_window_checkbox_rect(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> Option<(f32, f32, f32, f32, f32, f32, i32, i32, i32)> {
        let ui = &self.db.ui;
        let b2 = ui.check_window_buttons.get(2)?;
        if b2.anim_normal < 0 && b2.anim_off < 0 {
            return None;
        }
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let cx = if ui.check_win_x > 0 { ui.check_win_x as f32 } else { sw * 0.5 };
        let cy = if ui.check_win_y > 0 { ui.check_win_y as f32 } else { sh * 0.5 };
        let draw_x = cx + b2.x as f32;
        let draw_y = cy + b2.y as f32;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::CheckWindow);
        let hit_anim = if b2.anim_cursor >= 0 { b2.anim_cursor } else { b2.anim_normal };
        let hb = metrics.spm_bounds(&spm, hit_anim, -1);
        let (rx, ry, rw, rh) = if hb.width() > 0 && hb.height() > 0 {
            (draw_x + hb.left as f32, draw_y + hb.top as f32, hb.width() as f32, hb.height() as f32)
        } else {
            (draw_x - 16.0, draw_y - 16.0, 280.0, 32.0)
        };
        Some((rx, ry, rw, rh, draw_x, draw_y, b2.anim_normal, b2.anim_off, b2.anim_cursor))
    }

    pub fn extra_mode_tab_rects(&self, metrics: &mut dyn AssetMetrics) -> Vec<(usize, f32, f32, f32, f32, i32, i32, String)> {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeBar);
        let bar_x = ui.extra_mode_bar_x as f32;
        let mut out = Vec::new();
        for (idx, b) in ui.extra_mode_bar_buttons.iter().enumerate() {
            let a = if b.anim_normal >= 0 { b.anim_normal } else { b.anim_off };
            if a < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, a, -1);
            if bb.width() <= 0 || bb.height() <= 0 {
                continue;
            }
            out.push((
                idx,
                bar_x + b.x as f32 + bb.left as f32,
                b.y as f32 + bb.top as f32,
                bb.width() as f32,
                bb.height() as f32,
                b.anim_normal,
                b.anim_off,
                b.help.clone(),
            ));
        }
        out
    }

    pub fn extra_mode_ctrl_rects(&self, metrics: &mut dyn AssetMetrics) -> Vec<(usize, f32, f32, f32, f32, i32, String)> {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeControlBar);
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let base_x = ui.extra_mode_ctrl_bar_x as f32;
        let mut out = Vec::new();
        for (idx, b) in ui.extra_mode_ctrl_buttons.iter().enumerate() {
            if b.anim_normal < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, b.anim_normal, -1);
            if bb.width() <= 0 || bb.height() <= 0 {
                continue;
            }
            let dx = if base_x > 0.0 && b.x < 0 {
                base_x + b.x as f32
            } else if b.x < 0 {
                sw + b.x as f32
            } else {
                base_x + b.x as f32
            };
            let dy = if b.y < 0 { sh + b.y as f32 - 8.0 } else { b.y as f32 };
            let rx = (dx + bb.left as f32).clamp(8.0, (sw - bb.width() as f32 - 8.0).max(8.0));
            let ry = (dy + bb.top as f32).clamp(8.0, (sh - bb.height() as f32 - 8.0).max(8.0));
            out.push((
                idx,
                rx,
                ry,
                bb.width() as f32,
                bb.height() as f32,
                b.anim_normal,
                b.help.clone(),
            ));
        }
        out
    }

    /// Bottom-right native SoundBar geometry for all ExtraMode screens (`SoundBar.spm` + `button.dat cat[9]`).
    /// Returns `(bar_x, bar_y, Vec<(btn_idx, rx, ry, rw, rh, anim, help)>)`.
    pub fn sound_bar_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> (f32, f32, Vec<(usize, f32, f32, f32, f32, i32, String)>) {
        let ui = &self.db.ui;
        let spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::SoundBar);
        let sh = self.db.screen_height as f32;
        let bg_b = if ui.sound_bar_anim >= 0 {
            metrics.spm_bounds(&spm, ui.sound_bar_anim, -1)
        } else {
            Default::default()
        };
        let bar_h = bg_b.height().max(46) as f32;
        let bar_x = ui.sound_bar_x.max(0) as f32;
        let bar_y = sh - bar_h - 8.0;
        let mut out = Vec::new();
        let is_playing = self
            .audio
            .lock()
            .map(|a| a.current_bgm_no() >= 0 && !a.is_bgm_paused())
            .unwrap_or(false);
        let loop_btn_idx = 4 + (self.extra_music_loop_mode as usize % 3);
        for (idx, b) in ui.sound_bar_buttons.iter().enumerate() {
            // Indices 4, 5, 6 share the same slot and represent Loop1 / LoopAll / Random
            if (4..=6).contains(&idx) && idx != loop_btn_idx {
                continue;
            }
            let anim = if idx == 1 && is_playing && b.anim_off >= 0 {
                b.anim_off
            } else {
                b.anim_normal
            };
            if anim < 0 {
                continue;
            }
            let bb = metrics.spm_bounds(&spm, anim, -1);
            if bb.width() <= 0 || bb.height() <= 0 {
                continue;
            }
            out.push((
                idx,
                bar_x + b.x as f32 + bb.left as f32,
                bar_y + b.y as f32 + bb.top as f32,
                bb.width() as f32,
                bb.height() as f32,
                anim,
                b.help.clone(),
            ));
        }
        (bar_x, bar_y, out)
    }

    fn handle_sound_bar_click(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) -> bool {
        let (_, _, btns) = self.sound_bar_rects(metrics);
        for (idx, rx, ry, rw, rh, _, _) in btns {
            if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                self.play_system_se(SYSTEMSE_SELECT);
                let unlocked: Vec<i32> = self
                    .db
                    .music_mode_bgms
                    .iter()
                    .copied()
                    .filter(|&b| self.is_bgm_unlocked(b))
                    .collect();
                let cur_bgm = self.audio.lock().map(|a| a.current_bgm_no()).unwrap_or(-1);
                match idx {
                    0 => {
                        // Prev BGM
                        if !unlocked.is_empty() {
                            let pos = unlocked.iter().position(|&b| b == cur_bgm).unwrap_or(0);
                            let next = if pos == 0 { unlocked.len() - 1 } else { pos - 1 };
                            self.extra_bgm_changed = true;
                            self.play_bgm_by_no(unlocked[next], 100, 0, 100);
                        }
                    }
                    1 => {
                        // Play / Pause
                        if cur_bgm >= 0 {
                            self.extra_bgm_changed = true;
                            if let Ok(mut a) = self.audio.lock() {
                                a.toggle_bgm_pause();
                            }
                        } else if let Some(&first) = unlocked.first() {
                            self.extra_bgm_changed = true;
                            self.play_bgm_by_no(first, 100, 0, 100);
                        }
                    }
                    2 => {
                        // Stop
                        self.extra_bgm_changed = true;
                        if let Ok(mut a) = self.audio.lock() {
                            a.stop_bgm();
                        }
                    }
                    3 => {
                        // Next BGM
                        if !unlocked.is_empty() {
                            let pos = unlocked.iter().position(|&b| b == cur_bgm).unwrap_or(unlocked.len() - 1);
                            let next = (pos + 1) % unlocked.len();
                            self.extra_bgm_changed = true;
                            self.play_bgm_by_no(unlocked[next], 100, 0, 100);
                        }
                    }
                    4 | 5 | 6 => {
                        self.extra_music_loop_mode = (self.extra_music_loop_mode + 1) % 3;
                    }
                    _ => {}
                }
                return true;
            }
        }
        false
    }

    pub fn extra_mode_cg_entries_for_tab(&self, char_tab: usize) -> Vec<usize> {
        let em = &self.db.ui.extra_mode;
        if em.cg_tab_count <= 1 {
            return (0..self.db.cg_mode_full.len()).collect();
        }
        let filtered: Vec<usize> = self
            .db
            .cg_mode_full
            .iter()
            .enumerate()
            .filter(|(_, e)| e.tab_id as usize == char_tab)
            .map(|(i, _)| i)
            .collect();
        if filtered.is_empty() && char_tab == 0 {
            (0..self.db.cg_mode_full.len()).collect()
        } else {
            filtered
        }
    }

    pub fn extra_mode_replay_entries_for_tab(&self, char_tab: usize) -> Vec<usize> {
        let em = &self.db.ui.extra_mode;
        if em.replay_tab_count <= 1 {
            return (0..self.db.replay_mode_entries.len()).collect();
        }
        let filtered: Vec<usize> = self
            .db
            .replay_mode_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.tab_id as usize == char_tab)
            .map(|(i, _)| i)
            .collect();
        if filtered.is_empty() && char_tab == 0 {
            (0..self.db.replay_mode_entries.len()).collect()
        } else {
            filtered
        }
    }

    pub fn is_replay_entry_unlocked(&self, entry: &nexas_assets::ReplayModeEntry) -> bool {
        if entry.sys_flg >= 0
            && self
                .persistent
                .system_flags
                .get(&entry.sys_flg)
                .copied()
                .unwrap_or(0)
                != 0
        {
            return true;
        }
        self.persistent
            .replay_flags
            .get(&entry.replay_no)
            .copied()
            .unwrap_or(0)
            != 0
    }

    pub fn extra_mode_replay_tab_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> Vec<(usize, i32, f32, f32, f32, f32)> {
        let em = &self.db.ui.extra_mode;
        let count = em.replay_tab_count.max(0) as usize;
        if count == 0 {
            return Vec::new();
        }
        let spm = self
            .db
            .ui
            .resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeTabButton);
        let base_anim = em.cg_tab_count.max(0);
        let base_y = (em.replay_tab_frame_y + em.replay_tab_btn_rel_y) as f32;
        let step_h = em.replay_tab_btn_h.max(48) as f32;
        let mut out = Vec::new();
        for i in 0..count {
            let anim = base_anim + i as i32;
            let bb = metrics.spm_bounds(&spm, anim, -1);
            let w = if bb.width() > 0 { bb.width() as f32 } else { 260.0 };
            let h = if bb.height() > 0 { bb.height() as f32 } else { step_h - 10.0 };
            let x = bb.left as f32;
            out.push((i, anim, x, base_y + i as f32 * step_h, w, h));
        }
        out
    }

    /// Left sidebar rects for ExtraMode -> CONSTAGRAM (3 heroine tabs + gap + Feed/Story tabs).
    /// Returns `(heroine_rects: Vec<(tab_idx, x, y, w, h)>, feed_rect, story_rect)`.
    pub fn extra_consta_sidebar_rects(
        &self,
        metrics: &mut dyn AssetMetrics,
    ) -> (
        Vec<(usize, f32, f32, f32, f32)>,
        (f32, f32, f32, f32),
        (f32, f32, f32, f32),
    ) {
        let em = &self.db.ui.extra_mode;
        let spm = self
            .db
            .ui
            .resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeTabButton);
        let base_y = (em.cg_tab_frame_y + em.cg_tab_btn_rel_y).max(100) as f32;
        let step_h = 146.0f32;
        let mut heroines = Vec::new();
        for i in 0..3usize {
            let bb = metrics.spm_bounds(&spm, i as i32, -1);
            let w = if bb.width() > 0 { bb.width() as f32 } else { 466.0 };
            let h = if bb.height() > 0 { bb.height() as f32 } else { 140.0 };
            let x = if bb.left != 0 { bb.left as f32 } else { 0.0 };
            heroines.push((i, x, base_y + i as f32 * step_h, w, h));
        }
        let fb = metrics.spm_bounds(&spm, 19, -1);
        let sb = metrics.spm_bounds(&spm, 20, -1);
        let feed_y = base_y + 3.0 * step_h + 40.0;
        let story_y = feed_y + step_h;
        let feed_rect = (
            if fb.width() > 0 { fb.left as f32 } else { 50.0 },
            feed_y,
            if fb.width() > 0 { fb.width() as f32 } else { 416.0 },
            if fb.height() > 0 { fb.height() as f32 } else { 140.0 },
        );
        let story_rect = (
            if sb.width() > 0 { sb.left as f32 } else { 50.0 },
            story_y,
            if sb.width() > 0 { sb.width() as f32 } else { 416.0 },
            if sb.height() > 0 { sb.height() as f32 } else { 140.0 },
        );
        (heroines, feed_rect, story_rect)
    }

    /// Shared dynamic row layout for BackLog (exact match to both Seifuku 1080p & Ai Kiss 720p PC.).
    /// Returns `(backlog_index, y, row_h)` ordered top-to-bottom.
    pub fn backlog_visible_rows(
        &self,
        scroll: usize,
        metrics: &mut dyn AssetMetrics,
    ) -> Vec<(usize, f32, f32)> {
        let ui = &self.db.ui;
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let bkl_spm = ui.resolve_ui_spm(nexas_assets::UiSpmKind::BackLog);
        let ff_h = if ui.backlog_face_frame_anim >= 0 {
            let b = metrics.spm_bounds(&bkl_spm, ui.backlog_face_frame_anim, -1);
            if b.height() > 0 { b.height() as f32 } else { (sh * 0.165).clamp(110.0, 184.0) }
        } else {
            (sh * 0.165).clamp(110.0, 184.0)
        };
        let px = ui.get_message_font(3).height.clamp(22, 34) as f32;
        let line_step = px + (ui.get_message_font(3).line_spacing.clamp(8, 24) as f32 * 0.65);
        let margin_y = ui.backlog_margin_y.clamp(8, 48) as f32;
        let y0 = (sh * 0.038).clamp(24.0, 48.0);
        let bottom_pad = (ui.bar_width.max(40) + 18) as f32;
        let avail_h = (sh - y0 - bottom_pad).max(160.0);
        let text_x = ui.backlog_text_x.clamp(200, (sw as i32) / 2) as f32;
        let msg_x = text_x + ui.backlog_msg_x.max(12) as f32;
        let max_line_w = (sw - ui.bar_width.max(30) as f32 - msg_x - 36.0).max(260.0);

        let total = self.backlog.len();
        let end = total.saturating_sub(scroll);
        if end == 0 {
            return Vec::new();
        }

        let mut rev_rows: Vec<(usize, f32)> = Vec::new();
        let mut used_h = 0.0f32;
        let mut idx = end;
        while idx > 0 {
            idx -= 1;
            let entry = &self.backlog[idx];
            // Estimate wrapped line count conservatively
            let clean = entry.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut est_w = 0.0f32;
            for ch in clean.chars() {
                est_w += if ch.is_ascii() { px * 0.56 } else { px * 1.0 } + 1.0;
            }
            let est_lines = ((est_w / max_line_w).ceil() as usize).clamp(1, 3);
            let has_spk = !entry.speaker.is_empty();
            let text_h =
                (if has_spk { line_step } else { 0.0 }) + est_lines as f32 * line_step + 28.0;
            let face_h = if !entry.face_file.is_empty() {
                ff_h + 18.0
            } else {
                0.0
            };
            let min_h = if !entry.voice_id.is_empty() {
                (sh * 0.095).clamp(62.0, 124.0)
            } else {
                (sh * 0.072).clamp(50.0, 96.0)
            };
            let row_h = text_h.max(face_h).max(min_h);
            let add_h = if rev_rows.is_empty() { row_h } else { row_h + margin_y };
            if !rev_rows.is_empty() && used_h + add_h > avail_h {
                break;
            }
            used_h += add_h;
            rev_rows.push((idx, row_h));
            if rev_rows.len() >= 10 {
                break;
            }
        }
        rev_rows.reverse();
        // Anchor BackLog entries cleanly at the bottom right above SystemBar (matching Windows NeXAS
        // across Ai Kiss, Aonatsu, Seifuku, Seifuku 2.5, and Nekura.). Full pages naturally reach y0.
        let mut y = (sh - bottom_pad - used_h).max(y0);
        let mut out = Vec::with_capacity(rev_rows.len());
        for (bi, rh) in rev_rows {
            out.push((bi, y, rh));
            y += rh + margin_y;
        }
        out
    }

    fn enter_extra_mode(&mut self, mode: usize) {
        let cur_bgm = self.audio.lock().map(|a| a.current_bgm_no()).unwrap_or(-1);
        self.pre_extra_bgm = if cur_bgm >= 0 { Some(cur_bgm) } else { None };
        self.extra_bgm_changed = false;
        self.overlay = OverlayState::ExtraMode {
            mode,
            char_tab: 0,
            cg_page: 0,
            consta_story: false,
            hide_ui: false,
            viewing_cg: None,
        };
    }

    fn exit_extra_mode(&mut self) {
        self.overlay = OverlayState::None;
        if self.extra_bgm_changed {
            self.extra_bgm_changed = false;
            if let Some(prev) = self.pre_extra_bgm.take() {
                self.play_bgm_by_no(prev, 100, 0, 100);
            } else if let Ok(mut a) = self.audio.lock() {
                a.stop_bgm();
            }
        } else {
            self.pre_extra_bgm = None;
        }
        self.saves.save_global(&self.persistent);
    }

    pub fn extra_mode_char_tab_rects(&self, metrics: &mut dyn AssetMetrics) -> Vec<(usize, f32, f32, f32, f32)> {
        let em = &self.db.ui.extra_mode;
        let count = em.cg_tab_count.max(0) as usize;
        if count == 0 {
            return Vec::new();
        }
        let spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeTabButton);
        let mut out = Vec::new();
        let base_y = (em.cg_tab_frame_y + em.cg_tab_btn_rel_y) as f32;
        let step_h = em.cg_tab_btn_h.max(48) as f32;
        for i in 0..count {
            let bb = metrics.spm_bounds(&spm, i as i32, -1);
            let w = if bb.width() > 0 { bb.width() as f32 } else { 320.0 };
            let h = if bb.height() > 0 { bb.height() as f32 } else { step_h - 10.0 };
            let x = bb.left as f32;
            out.push((i, x, base_y + i as f32 * step_h, w, h));
        }
        out
    }

    fn quick_jump_to_backlog(&mut self, idx: usize) {
        let Some(snap) = self.backlog.get(idx).and_then(|e| e.snapshot.clone()) else {
            self.play_system_se(SYSTEMSE_FAIL);
            return;
        };
        if self.restore_from_save_data(*snap) {
            self.backlog.truncate(idx + 1);
            self.play_system_se(SYSTEMSE_LOAD);
            self.show_info_message("クイックジャンプしました", InfoMsgKind::Normal);
        } else {
            self.play_system_se(SYSTEMSE_FAIL);
        }
    }

    fn handle_overlay_click(&mut self, vx: f32, vy: f32, metrics: &mut dyn AssetMetrics) {
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        match self.overlay.clone() {
            OverlayState::SystemMenu => {
                let (_, _, btns) = self.system_bar_rects(metrics);
                if !btns.is_empty() {
                    if self.handle_system_bar_click(vx, vy, metrics) {
                        return;
                    }
                    // Clicking outside SystemBar closes SystemMenu cleanly (Windows NeXAS UX)
                    self.play_system_se(SYSTEMSE_CANCEL);
                    self.overlay = OverlayState::None;
                } else {
                    let bw = (sw * 0.22).clamp(220.0, 320.0);
                    let bh = (sh * 0.065).clamp(44.0, 62.0);
                    let x = (sw - bw) * 0.5;
                    let y0 = (sh - 5.0 * (bh + 12.0)) * 0.5;
                    for i in 0..5 {
                        let y = y0 + i as f32 * (bh + 12.0);
                        if vx >= x && vx <= x + bw && vy >= y && vy <= y + bh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            match i {
                                0 if self.save_enabled => self.overlay = OverlayState::SaveMenu {
                                    page: 0,
                                    tool_mode: SaveToolMode::Normal,
                                    move_src: None,
                                },
                                1 => self.overlay = OverlayState::LoadMenu {
                                    page: 0,
                                    tool_mode: SaveToolMode::Normal,
                                    move_src: None,
                                },
                                2 => self.overlay = OverlayState::ConfigMenu { tab: 0 },
                                3 if self.return_title_enabled => {
                                    self.overlay = OverlayState::CheckWindow {
                                        anim_idx: self.db.ui.check_win_return_title_anim,
                                        prompt: "Return to Title?".into(),
                                        action: CheckWindowAction::ReturnTitle,
                                    };
                                }
                                _ => self.overlay = OverlayState::None,
                            }
                            return;
                        }
                    }
                }
            }
            OverlayState::SaveMenu { page, tool_mode, move_src }
            | OverlayState::LoadMenu { page, tool_mode, move_src } => {
                if self.handle_system_bar_click(vx, vy, metrics) {
                    return;
                }
                let is_save = matches!(self.overlay, OverlayState::SaveMenu { .. });
                let (tab_y, tab_rects) = self.save_tab_rects(metrics);
                if !tab_rects.is_empty() {
                    for (p, rx, ry, rw, rh, _, _, _) in tab_rects {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            if p < 13 {
                                self.overlay = if is_save {
                                    OverlayState::SaveMenu { page: p, tool_mode: SaveToolMode::Normal, move_src: None }
                                } else {
                                    OverlayState::LoadMenu { page: p, tool_mode: SaveToolMode::Normal, move_src: None }
                                };
                            } else {
                                let desired = match p {
                                    13 => SaveToolMode::Move,
                                    14 => SaveToolMode::Delete,
                                    _ => SaveToolMode::EditComment,
                                };
                                let next_mode = if tool_mode == desired { SaveToolMode::Normal } else { desired };
                                self.overlay = if is_save {
                                    OverlayState::SaveMenu { page, tool_mode: next_mode, move_src: None }
                                } else {
                                    OverlayState::LoadMenu { page, tool_mode: next_mode, move_src: None }
                                };
                            }
                            return;
                        }
                    }
                } else {
                    let tab_w = (sw * 0.072).clamp(72.0, 125.0);
                    for p in 0..10 {
                        let tx = 28.0 + p as f32 * (tab_w + 6.0);
                        if vx >= tx && vx <= tx + tab_w && vy >= tab_y && vy <= tab_y + 38.0 {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = if is_save {
                                OverlayState::SaveMenu { page: p, tool_mode: SaveToolMode::Normal, move_src: None }
                            } else {
                                OverlayState::LoadMenu { page: p, tool_mode: SaveToolMode::Normal, move_src: None }
                            };
                            return;
                        }
                    }
                }
                // Slot grid using exact button.dat cat 3 coordinates.
                let slots_per_page = self.db.ui.save_slot_count.clamp(1, 12) as usize;
                let rects = self.save_slot_rects(slots_per_page);
                for (i, (rx, ry, rw, rh)) in rects.into_iter().enumerate() {
                    if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                        let slot = page * slots_per_page + i;
                        match tool_mode {
                            SaveToolMode::Delete => {
                                if self.saves.has_slot(slot) {
                                    self.play_system_se(SYSTEMSE_SELECT);
                                    if self.confirm_enabled(5) {
                                        self.overlay = OverlayState::CheckWindow {
                                            anim_idx: self.check_win_anim(5),
                                            prompt: format!("Delete Slot #{}?", slot + 1),
                                            action: CheckWindowAction::DeleteSaveSlot(slot),
                                        };
                                    } else {
                                        self.saves.delete_slot(slot);
                                        self.show_info_message(format!("No.{}を削除しました", slot + 1), InfoMsgKind::Normal);
                                    }
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            }
                            SaveToolMode::Move => {
                                if let Some(src) = move_src {
                                    if src != slot {
                                        self.play_system_se(SYSTEMSE_SELECT);
                                        if self.confirm_enabled(4) {
                                            self.overlay = OverlayState::CheckWindow {
                                                anim_idx: self.check_win_anim(4),
                                                prompt: "Move/Swap save data?".into(),
                                                action: CheckWindowAction::SwapSaveSlot(src, slot),
                                            };
                                        } else {
                                            self.saves.swap_slots(src, slot);
                                            self.show_info_message("セーブデータを移動しました", InfoMsgKind::Normal);
                                            self.overlay = if is_save {
                                                OverlayState::SaveMenu { page, tool_mode: SaveToolMode::Normal, move_src: None }
                                            } else {
                                                OverlayState::LoadMenu { page, tool_mode: SaveToolMode::Normal, move_src: None }
                                            };
                                        }
                                    }
                                } else if self.saves.has_slot(slot) {
                                    self.play_system_se(SYSTEMSE_SELECT);
                                    self.overlay = if is_save {
                                        OverlayState::SaveMenu { page, tool_mode, move_src: Some(slot) }
                                    } else {
                                        OverlayState::LoadMenu { page, tool_mode, move_src: Some(slot) }
                                    };
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            }
                            SaveToolMode::EditComment => {
                                if let Some(meta) = self.saves.get_slot_meta(slot) {
                                    self.play_system_se(SYSTEMSE_SELECT);
                                    self.pending_text_edit = Some(PendingTextEdit {
                                        field: 1000 + slot,
                                        title: format!("Edit Comment (Slot #{})", slot + 1),
                                        current: if !meta.custom_comment.is_empty() {
                                            meta.custom_comment
                                        } else {
                                            meta.message_excerpt
                                        },
                                        max_len: 40,
                                    });
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            }
                            SaveToolMode::Normal => {
                                if is_save {
                                    if page >= 10 {
                                        // AutoSave / QuickSave pages are read-only in SaveMenu
                                        self.play_system_se(SYSTEMSE_FAIL);
                                    } else {
                                        self.play_system_se(SYSTEMSE_SAVE);
                                        if self.confirm_enabled(0) {
                                            self.overlay = OverlayState::CheckWindow {
                                                anim_idx: self.check_win_anim(0),
                                                prompt: format!("Save to Slot #{}?", slot + 1),
                                                action: CheckWindowAction::SaveSlot(slot),
                                            };
                                        } else {
                                            self.pending_save_slot = Some(slot);
                                            self.overlay = OverlayState::None;
                                        }
                                    }
                                } else if self.saves.has_slot(slot) {
                                    self.play_system_se(SYSTEMSE_LOAD);
                                    if self.confirm_enabled(1) {
                                        self.overlay = OverlayState::CheckWindow {
                                            anim_idx: self.check_win_anim(1),
                                            prompt: format!("Load Slot #{}?", slot + 1),
                                            action: CheckWindowAction::LoadSlot(slot),
                                        };
                                    } else {
                                        self.load_from_slot(slot);
                                    }
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            }
                        }
                        return;
                    }
                }
            }
            OverlayState::BackLog { scroll } => {
                if self.handle_system_bar_click(vx, vy, metrics) {
                    return;
                }
                let sb_w = self.db.ui.bar_width.max(30) as f32;
                if vx >= sw - sb_w - 16.0 {
                    if vy < sh * 0.5 {
                        self.overlay = OverlayState::BackLog {
                            scroll: scroll.saturating_add(2).min(self.backlog.len().saturating_sub(1)),
                        };
                    } else {
                        self.overlay = OverlayState::BackLog {
                            scroll: scroll.saturating_sub(2),
                        };
                    }
                    return;
                }
                let rows = self.backlog_visible_rows(scroll, metrics);
                let text_x = self.db.ui.backlog_text_x.clamp(200, (sw as i32) / 2) as f32;
                for (idx, ry, rh) in rows {
                    if vy >= ry && vy < ry + rh {
                        if let Some(entry) = self.backlog.get(idx) {
                            if vx >= text_x {
                                // RIGHT panel = QuickJump to this scene.
                                if entry.snapshot.is_some() {
                                    self.play_system_se(SYSTEMSE_SELECT);
                                    if self.confirm_enabled(11) {
                                        self.overlay = OverlayState::CheckWindow {
                                            anim_idx: self.check_win_anim(11),
                                            prompt: "Jump to this scene?".into(),
                                            action: CheckWindowAction::QuickJump(idx),
                                        };
                                    } else {
                                        self.quick_jump_to_backlog(idx);
                                    }
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            } else if !entry.voice_id.is_empty() {
                                // LEFT panel = Voice Replay.
                                let vid = entry.voice_id.clone();
                                self.play_voice_file(&vid);
                            }
                        }
                        break;
                    }
                }
            }
            OverlayState::ConfigMenu { tab } => {
                if self.handle_system_bar_click(vx, vy, metrics) {
                    return;
                }
                let cur_tab = tab.min(8);
                // Font color dropdown popup click interception on MESSAGE tab (tab 3)
                if cur_tab == 3 && self.cfg_font_color_open {
                    if let Some(cs2) = self.db.ui.config_strings.get(2) {
                        let panel_y = self.config_panel_y(metrics);
                        let dx = cs2.x as f32 - 125.0;
                        let dy = cs2.y as f32 + panel_y + 20.0;
                        let item_h = 34.0f32;
                        let count = (1 + self.db.chars.len().min(7)).min(8);
                        if vx >= dx && vx <= dx + 250.0 && vy >= dy && vy <= dy + count as f32 * item_h {
                            let picked = ((vy - dy) / item_h) as usize;
                            self.cfg_font_color_idx = picked.min(count.saturating_sub(1));
                            self.play_system_se(SYSTEMSE_SELECT);
                        }
                    }
                    self.cfg_font_color_open = false;
                    return;
                }
                // 1. Native TabBar Config tabs (0..8 = tabs, 9 = reset page, 10 = reset all)
                let (_, cfg_tabs) = self.config_tab_rects(metrics);
                for (t_idx, rx, ry, rw, rh, _, _) in cfg_tabs {
                    if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                        self.play_system_se(SYSTEMSE_SELECT);
                        if t_idx < 9 {
                            self.overlay = OverlayState::ConfigMenu { tab: t_idx };
                        } else if self.confirm_enabled(6) {
                            self.overlay = OverlayState::CheckWindow {
                                anim_idx: self.check_win_anim(6),
                                prompt: "Reset settings to default?".into(),
                                action: if t_idx == 9 {
                                    CheckWindowAction::ResetConfigPage(cur_tab)
                                } else {
                                    CheckWindowAction::ResetConfigAll
                                },
                            };
                        } else {
                            self.reset_config_defaults();
                        }
                        return;
                    }
                }
                // 2. Hit-test Command Palette & assignable input slots on KEYBOARD(5), MOUSE(6), TOUCH(7), GAMEPAD(8)
                if (5..=8).contains(&cur_tab) {
                    let panel_y = self.config_panel_y(metrics);
                    let cmd_spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::Command);
                    let cmd_base = self.db.ui.command_anim_base;
                    let tile_b = metrics.spm_bounds(&cmd_spm, cmd_base, -1);
                    let tw = if tile_b.width() > 0 { tile_b.width() as f32 } else { 96.0 };
                    let th = if tile_b.height() > 0 { tile_b.height() as f32 } else { 96.0 };
                    let ox = tile_b.left as f32;
                    let oy = tile_b.top as f32;
                    let cmd_btns = self.db.ui.command_list_buttons.clone();
                    for b in &cmd_btns {
                        let cmd_id = b.anim_normal - cmd_base;
                        if b.anim_normal < 0 || cmd_id <= 0 {
                            continue;
                        }
                        let disabled = (cur_tab == 6 && (23..=25).contains(&cmd_id))
                            || (cur_tab == 7 && cmd_id == 22);
                        if disabled {
                            continue;
                        }
                        let rx = b.x as f32 + ox;
                        let ry = b.y as f32 + panel_y + oy;
                        if vx >= rx && vx <= rx + tw && vy >= ry && vy <= ry + th {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.cfg_selected_cmd = if self.cfg_selected_cmd == cmd_id {
                                0
                            } else {
                                cmd_id
                            };
                            return;
                        }
                    }
                    let assign_val = if self.cfg_selected_cmd == 28 { 0 } else { self.cfg_selected_cmd };
                    if self.cfg_selected_cmd > 0 {
                        if cur_tab == 6 {
                            if let Some(sec) = self.db.ui.config_sections.get(18).cloned() {
                                for (si, b) in sec.iter().skip(11).take(8).enumerate() {
                                    let rx = b.x as f32 + ox;
                                    let ry = b.y as f32 + panel_y + oy;
                                    if vx >= rx && vx <= rx + tw && vy >= ry && vy <= ry + th {
                                        self.play_system_se(SYSTEMSE_SELECT);
                                        if self.persistent.config.mouse_cmds.len() < 8 {
                                            self.persistent.config.mouse_cmds = self.db.ui.default_mouse_cmds.to_vec();
                                        }
                                        self.persistent.config.mouse_cmds[si] = assign_val;
                                        self.saves.save_global(&self.persistent);
                                        return;
                                    }
                                }
                            }
                        } else if cur_tab == 7 {
                            if let Some(sec) = self.db.ui.config_sections.get(19).cloned() {
                                for (si, b) in sec.iter().skip(1).take(10).enumerate() {
                                    let rx = b.x as f32 + ox;
                                    let ry = b.y as f32 + panel_y + oy;
                                    if vx >= rx && vx <= rx + tw && vy >= ry && vy <= ry + th {
                                        self.play_system_se(SYSTEMSE_SELECT);
                                        if self.persistent.config.touch_cmds.len() < 10 {
                                            self.persistent.config.touch_cmds = self.db.ui.default_touch_cmds.to_vec();
                                        }
                                        self.persistent.config.touch_cmds[si] = assign_val;
                                        self.saves.save_global(&self.persistent);
                                        return;
                                    }
                                }
                            }
                        } else if cur_tab == 8 {
                            if let Some(sec) = self.db.ui.config_sections.get(20).cloned() {
                                for (si, b) in sec.iter().skip(1).take(15).enumerate() {
                                    let rx = b.x as f32 + ox;
                                    let ry = b.y as f32 + panel_y + oy;
                                    if vx >= rx && vx <= rx + tw && vy >= ry && vy <= ry + th {
                                        self.play_system_se(SYSTEMSE_SELECT);
                                        if self.persistent.config.gamepad_cmds.len() < 15 {
                                            self.persistent.config.gamepad_cmds = self.db.ui.default_gamepad_cmds.to_vec();
                                        }
                                        self.persistent.config.gamepad_cmds[si] = assign_val;
                                        self.saves.save_global(&self.persistent);
                                        return;
                                    }
                                }
                            }
                        } else if cur_tab == 5 {
                            let kb_spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::KeyboardButton);
                            if let Some(sec) = self.db.ui.config_sections.get(17).cloned() {
                                for (ki, b) in sec.iter().take(82).enumerate() {
                                    let kb = metrics.spm_bounds(&kb_spm, b.anim_normal.max(0), -1);
                                    let kw = if kb.width() > 0 { kb.width() as f32 } else { 56.0 };
                                    let kh = if kb.height() > 0 { kb.height() as f32 } else { 56.0 };
                                    let rx = b.x as f32 + kb.left as f32;
                                    let ry = b.y as f32 + panel_y + kb.top as f32;
                                    if vx >= rx && vx <= rx + kw && vy >= ry && vy <= ry + kh {
                                        self.play_system_se(SYSTEMSE_SELECT);
                                        if self.persistent.config.keyboard_cmds.len() < 82 {
                                            let mut base = self.db.ui.default_keyboard_cmds.clone();
                                            base.resize(82, 0);
                                            self.persistent.config.keyboard_cmds = base;
                                        }
                                        self.persistent.config.keyboard_cmds[ki] = assign_val;
                                        self.saves.save_global(&self.persistent);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }

                // 3. Hit-test ALL native Config controls (radios, checkboxes, sliders, test buttons, buttonex)
                let controls = self.config_tab_controls(cur_tab, metrics);
                if !controls.is_empty() {
                    for item in &controls {
                        if vx >= item.rx
                            && vx <= item.rx + item.rw
                            && vy >= item.ry
                            && vy <= item.ry + item.rh
                        {
                            self.handle_config_control_click(item, vx);
                            return;
                        }
                    }
                } else if self.db.ui.config_menu_anims[cur_tab] < 0 {
                    // Fallback sliders only when game has no Config.spm
                    let panel_x = sw * 0.14;
                    let panel_w = sw * 0.72;
                    let slider_x = panel_x + panel_w * 0.42;
                    let slider_w = panel_w * 0.46;
                    let row_h = (sh * 0.072).clamp(48.0, 72.0);
                    let y0 = sh * 0.16;
                    for i in 0..8 {
                        let y = y0 + i as f32 * row_h;
                        if vy >= y && vy <= y + row_h - 6.0 && vx >= slider_x - 20.0 && vx <= slider_x + slider_w + 20.0 {
                            let t = ((vx - slider_x) / slider_w).clamp(0.0, 1.0);
                            match i {
                                0 => self.persistent.config.window_alpha = (t * 32.0).round() as i32,
                                1 => self.persistent.config.text_speed = (t * 32.0).round() as i32,
                                2 => self.persistent.config.auto_speed = (t * 32.0).round() as i32,
                                3 => self.persistent.config.master_vol = t,
                                4 => self.persistent.config.bgm_vol = t,
                                5 => self.persistent.config.se_vol = t,
                                6 => self.persistent.config.voice_vol = t,
                                7 => self.persistent.config.sys_vol = t,
                                _ => {}
                            }
                            self.sync_audio_volumes();
                            self.saves.save_global(&self.persistent);
                            return;
                        }
                    }
                }
            }
            OverlayState::CheckWindow { action, .. } => {
                // Handle `"次回からは確認しない"` checkbox click first.
                if Self::check_window_has_checkbox(&action) {
                    if let Some((rx, ry, rw, rh, _, _, _, _, _)) = self.check_window_checkbox_rect(metrics) {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.check_win_dont_ask = !self.check_win_dont_ask;
                            self.play_system_se(SYSTEMSE_CURSOR);
                            return;
                        }
                    }
                }
                let (yes_rect, no_rect, _, _) = self.check_window_button_rects(metrics);
                if vx >= yes_rect.0
                    && vx <= yes_rect.0 + yes_rect.2
                    && vy >= yes_rect.1
                    && vy <= yes_rect.1 + yes_rect.3
                {
                    self.play_system_se(SYSTEMSE_SELECT);
                    if self.check_win_dont_ask {
                        if let Some(ci) = Self::check_window_confirm_key(&action) {
                            self.persistent
                                .config
                                .option_flags
                                .insert(format!("disp_confirm_{ci}"), 0);
                            self.saves.save_global(&self.persistent);
                        }
                    }
                    self.check_win_dont_ask = false;
                    self.overlay = OverlayState::None;
                    match action {
                        CheckWindowAction::SaveSlot(s) => self.pending_save_slot = Some(s),
                        CheckWindowAction::LoadSlot(s) => {
                            self.load_from_slot(s);
                        }
                        CheckWindowAction::QuickSave => self.pending_save_slot = Some(144),
                        CheckWindowAction::QuickLoad => {
                            self.load_from_slot(144);
                        }
                        CheckWindowAction::DeleteSaveSlot(s) => {
                            self.saves.delete_slot(s);
                            self.show_info_message(format!("No.{}を削除しました", s + 1), InfoMsgKind::Normal);
                            self.overlay = OverlayState::SaveMenu {
                                page: s / self.db.ui.save_slot_count.clamp(1, 12) as usize,
                                tool_mode: SaveToolMode::Normal,
                                move_src: None,
                            };
                        }
                        CheckWindowAction::SwapSaveSlot(a, b) => {
                            self.saves.swap_slots(a, b);
                            self.show_info_message("セーブデータを移動しました", InfoMsgKind::Normal);
                            self.overlay = OverlayState::SaveMenu {
                                page: b / self.db.ui.save_slot_count.clamp(1, 12) as usize,
                                tool_mode: SaveToolMode::Normal,
                                move_src: None,
                            };
                        }
                        CheckWindowAction::QuickJump(idx) => {
                            self.quick_jump_to_backlog(idx);
                        }
                        CheckWindowAction::ConfirmPlayerName => {
                            self.confirm_player_name_menu();
                        }
                        CheckWindowAction::ResetConfigPage(t) => {
                            self.reset_config_defaults();
                            self.overlay = OverlayState::ConfigMenu { tab: t };
                        }
                        CheckWindowAction::ResetConfigAll => {
                            self.reset_config_defaults();
                            self.overlay = OverlayState::ConfigMenu { tab: 0 };
                        }
                        CheckWindowAction::ReturnTitle => {
                            self.return_to_title();
                        }
                        CheckWindowAction::ExitGame => {
                            self.exit_requested = true;
                        }
                        CheckWindowAction::ScriptCheck(_) => {
                            self.val_int = 1;
                            self.val_is_str = false;
                        }
                    }
                } else if vx >= no_rect.0
                    && vx <= no_rect.0 + no_rect.2
                    && vy >= no_rect.1
                    && vy <= no_rect.1 + no_rect.3
                {
                    self.check_win_dont_ask = false;
                    self.play_system_se(SYSTEMSE_CANCEL);
                    match action {
                        CheckWindowAction::ScriptCheck(_) => {
                            self.val_int = 0;
                            self.val_is_str = false;
                            self.overlay = OverlayState::None;
                        }
                        CheckWindowAction::ConfirmPlayerName => {
                            self.overlay = OverlayState::PlayerNameMenu {
                                active_field: 0,
                                seiza_open: false,
                            };
                        }
                        CheckWindowAction::QuickJump(_) => {
                            self.overlay = OverlayState::BackLog { scroll: 0 };
                        }
                        CheckWindowAction::ResetConfigPage(t) => {
                            self.overlay = OverlayState::ConfigMenu { tab: t };
                        }
                        CheckWindowAction::ResetConfigAll => {
                            self.overlay = OverlayState::ConfigMenu { tab: 0 };
                        }
                        _ => {
                            self.overlay = OverlayState::None;
                        }
                    }
                }
            }
            OverlayState::MessageBox { .. } => {
                self.play_system_se(SYSTEMSE_SELECT);
                self.overlay = OverlayState::None;
            }
            OverlayState::ExtraMode {
                mode,
                char_tab,
                cg_page,
                consta_story,
                hide_ui,
                viewing_cg,
            } => {
                if hide_ui {
                    self.play_system_se(SYSTEMSE_CANCEL);
                    self.overlay = OverlayState::ExtraMode {
                        mode,
                        char_tab,
                        cg_page,
                        consta_story,
                        hide_ui: false,
                        viewing_cg,
                    };
                    return;
                }
                if let Some((entry_idx, var_idx)) = viewing_cg {
                    let next_var = self
                        .db
                        .cg_mode_full
                        .get(entry_idx)
                        .and_then(|e| {
                            ((var_idx + 1)..e.visual_nos.len())
                                .find(|&vi| self.persistent.cg_flags.get(&e.visual_nos[vi]).copied().unwrap_or(0) != 0)
                        });
                    self.overlay = OverlayState::ExtraMode {
                        mode,
                        char_tab,
                        cg_page,
                        consta_story,
                        hide_ui: false,
                        viewing_cg: next_var.map(|nv| (entry_idx, nv)),
                    };
                    return;
                }
                // SoundBar playback controls at bottom-right/bottom-center of all ExtraMode screens
                if self.handle_sound_bar_click(vx, vy, metrics) {
                    return;
                }
                // ExtraModeControlBar (0 = Hide UI, 1 = Exit/Return to Title)
                for (c_idx, rx, ry, rw, rh, _, _) in self.extra_mode_ctrl_rects(metrics) {
                    if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                        if c_idx == 0 {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ExtraMode {
                                mode,
                                char_tab,
                                cg_page,
                                consta_story,
                                hide_ui: true,
                                viewing_cg: None,
                            };
                            return;
                        } else if c_idx == 1 {
                            self.play_system_se(SYSTEMSE_CANCEL);
                            self.exit_extra_mode();
                            return;
                        }
                    }
                }
                // Top ExtraModeBar mode buttons (0=CG, 1=Music, 2=Replay, 3=Event, 4=Consta)
                let ex_tabs = self.extra_mode_tab_rects(metrics);
                if !ex_tabs.is_empty() {
                    for (t_idx, rx, ry, rw, rh, _, _, _) in ex_tabs {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ExtraMode {
                                mode: t_idx,
                                char_tab: 0,
                                cg_page: 0,
                                consta_story: false,
                                hide_ui: false,
                                viewing_cg: None,
                            };
                            return;
                        }
                    }
                } else if vy <= 88.0 && vx < 420.0 {
                    let new_mode = if vx < 210.0 { 0 } else { 1 };
                    self.play_system_se(SYSTEMSE_SELECT);
                    self.overlay = OverlayState::ExtraMode {
                        mode: new_mode,
                        char_tab: 0,
                        cg_page: 0,
                        consta_story: false,
                        hide_ui: false,
                        viewing_cg: None,
                    };
                    return;
                }
                let em = &self.db.ui.extra_mode;
                // Right scrollbar click paging for CG / Replay / Constagram
                let sb_w = self.db.ui.bar_width.max(30) as f32;
                if (mode == 0 || mode == 2 || mode == 4) && vx >= sw - sb_w - 16.0 {
                    let (total, per_page) = if mode == 0 {
                        (
                            self.extra_mode_cg_entries_for_tab(char_tab).len(),
                            (em.cg_cols.max(1) * em.cg_rows.max(1)) as usize,
                        )
                    } else if mode == 2 {
                        (
                            self.extra_mode_replay_entries_for_tab(char_tab).len(),
                            (em.replay_cols.max(1) * em.replay_rows.max(1)) as usize,
                        )
                    } else {
                        (
                            self.extra_consta_entries(char_tab, consta_story).len(),
                            (em.cg_cols.max(1) * em.cg_rows.max(1)) as usize,
                        )
                    };
                    let max_page = total.saturating_sub(1) / per_page.max(1);
                    if vy < sh * 0.5 && cg_page > 0 {
                        self.play_system_se(SYSTEMSE_CURSOR);
                        self.overlay = OverlayState::ExtraMode {
                            mode,
                            char_tab,
                            cg_page: cg_page - 1,
                            consta_story,
                            hide_ui: false,
                            viewing_cg: None,
                        };
                    } else if vy >= sh * 0.5 && cg_page < max_page {
                        self.play_system_se(SYSTEMSE_CURSOR);
                        self.overlay = OverlayState::ExtraMode {
                            mode,
                            char_tab,
                            cg_page: cg_page + 1,
                            consta_story,
                            hide_ui: false,
                            viewing_cg: None,
                        };
                    }
                    return;
                }
                if mode == 0 {
                    // Left character tabs
                    for (ti, rx, ry, rw, rh) in self.extra_mode_char_tab_rects(metrics) {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ExtraMode {
                                mode: 0,
                                char_tab: ti,
                                cg_page: 0,
                                consta_story: false,
                                hide_ui: false,
                                viewing_cg: None,
                            };
                            return;
                        }
                    }
                    // Exact system.dat CG thumbnail grid
                    let cols = em.cg_cols.max(1) as usize;
                    let rows = em.cg_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let entries = self.extra_mode_cg_entries_for_tab(char_tab);
                    let btn_spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeButton);
                    let tb = metrics.spm_bounds(&btn_spm, em.cg_thumb_anim, -1);
                    let cw = if tb.width() > 0 { tb.width() as f32 } else { (em.cg_step_x - 32).max(160) as f32 };
                    let ch = if tb.height() > 0 { tb.height() as f32 } else { (em.cg_step_y - 32).max(100) as f32 };
                    for i in 0..per_page {
                        let Some(&entry_idx) = entries.get(cg_page * per_page + i) else {
                            continue;
                        };
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.cg_start_x as f32 + c as f32 * em.cg_step_x as f32;
                        let ry = em.cg_start_y as f32 + r as f32 * em.cg_step_y as f32;
                        if vx >= rx && vx <= rx + cw && vy >= ry && vy <= ry + ch {
                            if let Some(e) = self.db.cg_mode_full.get(entry_idx) {
                                if self.is_cg_entry_unlocked(e) {
                                    self.play_system_se(SYSTEMSE_SELECT);
                                    self.overlay = OverlayState::ExtraMode {
                                        mode,
                                        char_tab,
                                        cg_page,
                                        consta_story,
                                        hide_ui: false,
                                        viewing_cg: Some((entry_idx, 0)),
                                    };
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            }
                            return;
                        }
                    }
                } else if mode == 1 {
                    let cols = em.music_cols.max(1) as usize;
                    let rows = em.music_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let btn_spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeButton);
                    let mb = metrics.spm_bounds(&btn_spm, em.music_btn_anim, -1);
                    let mw = if mb.width() > 0 { mb.width() as f32 } else { (em.music_step_x - 20).max(240) as f32 };
                    let mh = if mb.height() > 0 { mb.height() as f32 } else { (em.music_step_y - 12).max(46) as f32 };
                    for (i, &bgm_no) in self.db.music_mode_bgms.iter().take(per_page).enumerate() {
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.music_start_x as f32 + c as f32 * em.music_step_x as f32;
                        let ry = em.music_start_y as f32 + r as f32 * em.music_step_y as f32;
                        if vx >= rx && vx <= rx + mw && vy >= ry && vy <= ry + mh {
                            if self.is_bgm_unlocked(bgm_no) {
                                self.play_system_se(SYSTEMSE_SELECT);
                                self.extra_bgm_changed = true;
                                self.play_bgm_by_no(bgm_no, 100, 0, 100);
                            } else {
                                self.play_system_se(SYSTEMSE_FAIL);
                            }
                            return;
                        }
                    }
                } else if mode == 2 {
                    // Replay Mode (Ai Kiss, etc.)
                    for (ti, _, rx, ry, rw, rh) in self.extra_mode_replay_tab_rects(metrics) {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ExtraMode {
                                mode: 2,
                                char_tab: ti,
                                cg_page: 0,
                                consta_story: false,
                                hide_ui: false,
                                viewing_cg: None,
                            };
                            return;
                        }
                    }
                    let cols = em.replay_cols.max(1) as usize;
                    let rows = em.replay_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let entries = self.extra_mode_replay_entries_for_tab(char_tab);
                    let btn_spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeButton);
                    let tb = metrics.spm_bounds(&btn_spm, em.replay_thumb_anim, -1);
                    let cw = if tb.width() > 0 { tb.width() as f32 } else { (em.replay_step_x - 24).max(160) as f32 };
                    let ch = if tb.height() > 0 { tb.height() as f32 } else { (em.replay_step_y - 24).max(100) as f32 };
                    for i in 0..per_page {
                        let Some(&entry_idx) = entries.get(cg_page * per_page + i) else {
                            continue;
                        };
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.replay_start_x as f32 + c as f32 * em.replay_step_x as f32;
                        let ry = em.replay_start_y as f32 + r as f32 * em.replay_step_y as f32;
                        if vx >= rx && vx <= rx + cw && vy >= ry && vy <= ry + ch {
                            if let Some(entry) = self.db.replay_mode_entries.get(entry_idx).copied() {
                                if self.is_replay_entry_unlocked(&entry) {
                                    let rscript = self.db.replay_mode_script.clone();
                                    let rbank = self.db.replay_mode_bank;
                                    self.play_system_se(SYSTEMSE_SELECT);
                                    self.overlay = OverlayState::None;
                                    self.load_script(&rscript, rbank, &[entry.replay_no]);
                                } else {
                                    self.play_system_se(SYSTEMSE_FAIL);
                                }
                            }
                            return;
                        }
                    }
                } else if mode == 4 {
                    // ExtraMode CONSTAGRAM 3x3 thumbnail grid.
                    let (heroines, feed_r, story_r) = self.extra_consta_sidebar_rects(metrics);
                    for (ti, rx, ry, rw, rh) in heroines {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ExtraMode {
                                mode: 4,
                                char_tab: ti,
                                cg_page: 0,
                                consta_story,
                                hide_ui: false,
                                viewing_cg: None,
                            };
                            return;
                        }
                    }
                    if vx >= feed_r.0 && vx <= feed_r.0 + feed_r.2 && vy >= feed_r.1 && vy <= feed_r.1 + feed_r.3 {
                        self.play_system_se(SYSTEMSE_SELECT);
                        self.overlay = OverlayState::ExtraMode {
                            mode: 4,
                            char_tab,
                            cg_page: 0,
                            consta_story: false,
                            hide_ui: false,
                            viewing_cg: None,
                        };
                        return;
                    }
                    if vx >= story_r.0 && vx <= story_r.0 + story_r.2 && vy >= story_r.1 && vy <= story_r.1 + story_r.3 {
                        self.play_system_se(SYSTEMSE_SELECT);
                        self.overlay = OverlayState::ExtraMode {
                            mode: 4,
                            char_tab,
                            cg_page: 0,
                            consta_story: true,
                            hide_ui: false,
                            viewing_cg: None,
                        };
                        return;
                    }
                    let cols = em.cg_cols.max(1) as usize;
                    let rows = em.cg_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let entries: Vec<String> = self
                        .extra_consta_entries(char_tab, consta_story)
                        .into_iter()
                        .map(|p| p.post_id.clone())
                        .collect();
                    let btn_spm = self.db.ui.resolve_ui_spm(nexas_assets::UiSpmKind::ExtraModeButton);
                    let tb = metrics.spm_bounds(&btn_spm, em.cg_thumb_anim, -1);
                    let cw = if tb.width() > 0 { tb.width() as f32 } else { (em.cg_step_x - 32).max(160) as f32 };
                    let ch = if tb.height() > 0 { tb.height() as f32 } else { (em.cg_step_y - 32).max(100) as f32 };
                    for i in 0..per_page {
                        let Some(post_id) = entries.get(cg_page * per_page + i) else {
                            continue;
                        };
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.cg_start_x as f32 + c as f32 * em.cg_step_x as f32;
                        let ry = em.cg_start_y as f32 + r as f32 * em.cg_step_y as f32;
                        if vx >= rx && vx <= rx + cw && vy >= ry && vy <= ry + ch {
                            if self.is_consta_post_unlocked(post_id) {
                                self.play_system_se(SYSTEMSE_SELECT);
                                self.consta_story_char_idx = char_tab as i32;
                                let unlocked_list: Vec<String> = entries
                                    .iter()
                                    .filter(|id| self.is_consta_post_unlocked(id))
                                    .cloned()
                                    .collect();
                                let open_idx = unlocked_list
                                    .iter()
                                    .position(|id| id.eq_ignore_ascii_case(post_id))
                                    .unwrap_or(0);
                                self.persistent.consta_read_posts.insert(post_id.clone());
                                self.saves.save_global(&self.persistent);
                                self.overlay = OverlayState::ConstagramMenu {
                                    post_idx: open_idx,
                                    story_mode: consta_story,
                                    from_extra: true,
                                };
                            } else {
                                self.play_system_se(SYSTEMSE_FAIL);
                            }
                            return;
                        }
                    }
                }
            }
            OverlayState::ConstagramMenu {
                post_idx,
                story_mode,
                from_extra,
            } => {
                // ExtraMode shell controls when opened from ExtraMode Constagram 3x3 grid
                if from_extra {
                    if self.handle_sound_bar_click(vx, vy, metrics) {
                        return;
                    }
                    for (c_idx, rx, ry, rw, rh, _, _) in self.extra_mode_ctrl_rects(metrics) {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh && c_idx == 1 {
                            self.play_system_se(SYSTEMSE_CANCEL);
                            let tab = self.consta_story_char_idx.clamp(0, 2) as usize;
                            self.overlay = OverlayState::ExtraMode {
                                mode: 4,
                                char_tab: tab,
                                cg_page: 0,
                                consta_story: story_mode,
                                hide_ui: false,
                                viewing_cg: None,
                            };
                            self.saves.save_global(&self.persistent);
                            return;
                        }
                    }
                    for (t_idx, rx, ry, rw, rh, _, _, _) in self.extra_mode_tab_rects(metrics) {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ExtraMode {
                                mode: t_idx,
                                char_tab: 0,
                                cg_page: 0,
                                consta_story: false,
                                hide_ui: false,
                                viewing_cg: None,
                            };
                            return;
                        }
                    }
                    // Left sidebar Feed (anim 19) / Story (anim 20) mode switcher tabs
                    let em = &self.db.ui.extra_mode;
                    let base_y = (em.cg_tab_frame_y + em.cg_tab_btn_rel_y) as f32;
                    let step_h = em.cg_tab_btn_h.max(140) as f32;
                    for ti in 0..2usize {
                        let ty = base_y + ti as f32 * step_h;
                        if vx >= 40.0 && vx <= 470.0 && vy >= ty && vy <= ty + 140.0 {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.overlay = OverlayState::ConstagramMenu {
                                post_idx: 0,
                                story_mode: ti == 1,
                                from_extra: true,
                            };
                            return;
                        }
                    }
                }

                let (sc, base_x, base_y) = if from_extra {
                    (0.84f32, 540.0f32, 96.0f32)
                } else {
                    (1.0f32, (sw - 1109.0) * 0.5, 0.0f32)
                };
                // Convert screen click into local phone-frame coordinates (0..1109, 0..1080)
                let lx = (vx - base_x) / sc;
                let ly = (vy - base_y) / sc;
                let posts: Vec<String> = if story_mode {
                    self.consta_story_posts(from_extra, self.consta_story_char_idx)
                        .into_iter()
                        .map(|p| p.post_id.clone())
                        .collect()
                } else {
                    self.consta_feed_posts(from_extra)
                        .into_iter()
                        .map(|p| p.post_id.clone())
                        .collect()
                };

                // Back button INSIDE top-right of phone header (only in gameplay Constagram; Extra Archive uses bottom-left BACK.)
                if !from_extra && lx >= 884.0 && lx <= 976.0 && ly >= 130.0 && ly <= 220.0 {
                    self.play_system_se(SYSTEMSE_CANCEL);
                    if story_mode {
                        self.consta_story_char_idx = -1;
                        self.overlay = OverlayState::ConstagramMenu {
                            post_idx: 0,
                            story_mode: false,
                            from_extra: false,
                        };
                    } else {
                        self.overlay = OverlayState::None;
                    }
                    self.saves.save_global(&self.persistent);
                    return;
                }

                // Feed-only Up/Down scroll buttons and header Story avatars.
                if !story_mode {
                    if lx >= 884.0 && lx <= 976.0 && ly >= 286.0 && ly <= 380.0 {
                        if !posts.is_empty() && post_idx > 0 {
                            let next_idx = post_idx - 1;
                            self.play_system_se(SYSTEMSE_CURSOR);
                            self.persistent.consta_read_posts.insert(posts[next_idx].clone());
                            self.saves.save_global(&self.persistent);
                            self.overlay = OverlayState::ConstagramMenu { post_idx: next_idx, story_mode, from_extra };
                        }
                        return;
                    }
                    if lx >= 884.0 && lx <= 976.0 && ly >= 924.0 && ly <= 1018.0 {
                        if !posts.is_empty() && post_idx + 1 < posts.len() {
                            let next_idx = post_idx + 1;
                            self.play_system_se(SYSTEMSE_CURSOR);
                            self.persistent.consta_read_posts.insert(posts[next_idx].clone());
                            self.saves.save_global(&self.persistent);
                            self.overlay = OverlayState::ConstagramMenu { post_idx: next_idx, story_mode, from_extra };
                        }
                        return;
                    }
                    // Story Avatars in header row left of Back button (`x = 746, 630, 514`, `y = 120`)
                    if !from_extra {
                        let story_chars = self.consta_available_story_chars(false);
                        for (i, (cid, _)) in story_chars.into_iter().enumerate() {
                            let ax = 746.0 - i as f32 * 116.0;
                            let ay = 120.0;
                            if lx >= ax && lx <= ax + 110.0 && ly >= ay && ly <= ay + 112.0 {
                                self.play_system_se(SYSTEMSE_SELECT);
                                self.consta_story_char_idx = cid;
                                let first_sid = self
                                    .consta_story_posts(false, cid)
                                    .first()
                                    .map(|p| p.post_id.clone());
                                if let Some(sid) = first_sid {
                                    self.persistent.consta_read_posts.insert(sid);
                                    self.saves.save_global(&self.persistent);
                                }
                                self.overlay = OverlayState::ConstagramMenu {
                                    post_idx: 0,
                                    story_mode: true,
                                    from_extra: false,
                                };
                                return;
                            }
                        }
                    }
                }

                // 3-Frame Like Heart docked at bottom-right corner of the Feed (618x618 at 246,266) / Story photo.
                let (hx, hy) = if story_mode {
                    (178.0 + 750.0 - 65.0, 270.0 + 750.0 - 60.0)
                } else {
                    (246.0 + 618.0 - 60.0, 266.0 + 618.0 - 54.0)
                };
                if lx >= hx - 60.0 && lx <= hx + 60.0 && ly >= hy - 54.0 && ly <= hy + 54.0 {
                    if let Some(pid) = posts.get(post_idx) {
                        self.play_system_se(SYSTEMSE_SELECT);
                        if !self.persistent.consta_liked_posts.remove(pid) {
                            self.persistent.consta_liked_posts.insert(pid.clone());
                        }
                        self.saves.save_global(&self.persistent);
                    }
                    return;
                }

                // In Story Mode, tapping left/right halves of the Story photo navigates stories (Instagram UX.)
                if story_mode && lx >= 178.0 && lx <= 928.0 && ly >= 270.0 && ly <= 1020.0 {
                    if lx < 420.0 && post_idx > 0 {
                        let next_idx = post_idx - 1;
                        self.play_system_se(SYSTEMSE_CURSOR);
                        self.persistent.consta_read_posts.insert(posts[next_idx].clone());
                        self.saves.save_global(&self.persistent);
                        self.overlay = OverlayState::ConstagramMenu { post_idx: next_idx, story_mode, from_extra };
                    } else if post_idx + 1 < posts.len() {
                        let next_idx = post_idx + 1;
                        self.play_system_se(SYSTEMSE_CURSOR);
                        self.persistent.consta_read_posts.insert(posts[next_idx].clone());
                        self.saves.save_global(&self.persistent);
                        self.overlay = OverlayState::ConstagramMenu { post_idx: next_idx, story_mode, from_extra };
                    }
                    return;
                }

                // Clicking outside the phone frame closes Constagram when opened from ADV gameplay
                if !from_extra && (lx < 0.0 || lx > 1109.0) {
                    self.play_system_se(SYSTEMSE_CANCEL);
                    self.overlay = OverlayState::None;
                    self.saves.save_global(&self.persistent);
                }
            }
            OverlayState::PlayerNameMenu {
                active_field,
                seiza_open,
            } => {
                let (fields, ok_rect, def_rect, title_rect, seiza_rects) =
                    self.player_name_rects(metrics);
                if seiza_open {
                    let opts = zodiac_options(&self.db.ui.player_name.defaults[2]);
                    for (si, rx, ry, rw, rh) in seiza_rects {
                        if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                            self.play_system_se(SYSTEMSE_SELECT);
                            self.player_names[2] = opts[si].to_owned();
                            self.player_name_changed[2] =
                                self.player_names[2] != self.db.ui.player_name.defaults[2];
                            self.overlay = OverlayState::PlayerNameMenu {
                                active_field: 2,
                                seiza_open: false,
                            };
                            return;
                        }
                    }
                    // Clicking outside zodiac dropdown closes it cleanly
                    self.overlay = OverlayState::PlayerNameMenu {
                        active_field,
                        seiza_open: false,
                    };
                    return;
                }
                // Check Last / First / Zodiak(Nick) fields
                let labels = ["Last Name", "First Name", "Nickname"];
                for (fi, &(rx, ry, rw, rh)) in fields.iter().enumerate() {
                    if vx >= rx && vx <= rx + rw && vy >= ry && vy <= ry + rh {
                        self.play_system_se(SYSTEMSE_CURSOR);
                        if fi == 2 && self.db.ui.player_name.has_seiza_dropdown {
                            self.overlay = OverlayState::PlayerNameMenu {
                                active_field: 2,
                                seiza_open: true,
                            };
                        } else {
                            self.overlay = OverlayState::PlayerNameMenu {
                                active_field: fi,
                                seiza_open: false,
                            };
                            self.pending_text_edit = Some(PendingTextEdit {
                                field: fi,
                                title: labels[fi].to_owned(),
                                current: self.player_names[fi].clone(),
                                max_len: self.db.ui.player_name.max_lens[fi].max(1),
                            });
                        }
                        return;
                    }
                }
                // Check START. / OK button -> open CheckWindow[15] confirmation dialog.
                let (ox, oy, ow, oh) = ok_rect;
                if vx >= ox && vx <= ox + ow && vy >= oy && vy <= oy + oh {
                    self.request_confirm_player_name();
                    return;
                }
                // Check Default button (if configured)
                if let Some((dx, dy, dw, dh)) = def_rect {
                    if vx >= dx && vx <= dx + dw && vy >= dy && vy <= dy + dh {
                        self.play_system_se(SYSTEMSE_SELECT);
                        self.player_names = self.db.ui.player_name.defaults.clone();
                        self.player_name_changed = [false; 3];
                        return;
                    }
                }
                // Check Title/Cancel button (if configured)
                if let Some((tx, ty, tw, th)) = title_rect {
                    if vx >= tx && vx <= tx + tw && vy >= ty && vy <= ty + th {
                        self.play_system_se(SYSTEMSE_CANCEL);
                        self.overlay = OverlayState::None;
                        self.pending_text_edit = None;
                        self.val_int = 0;
                        self.val_is_str = false;
                        return;
                    }
                }
            }
            OverlayState::ProduceMenu {
                produce_id,
                selected_item,
                selected_touch,
                picking_touch,
            } => {
                let scale = (sw / 1920.0).max(0.5);
                let px_x = sw * 0.48;
                let px_y = sh * 0.34;
                let card_w = 248.0 * scale;
                let card_h = 260.0 * scale;
                let gap = 22.0 * scale;

                let has_touch = self
                    .db
                    .produce_touch_items
                    .get(produce_id)
                    .is_some_and(|arr| arr.iter().any(|c| !c.label.is_empty() || c.item_idx > 0));

                for ci in 0..3usize {
                    let cx = px_x + ci as f32 * (card_w + gap);
                    let cy = px_y;
                    if vx >= cx && vx <= cx + card_w && vy >= cy && vy <= cy + card_h {
                        self.play_system_se(SYSTEMSE_CURSOR);
                        if picking_touch {
                            self.overlay = OverlayState::ProduceMenu {
                                produce_id,
                                selected_item,
                                selected_touch: ci,
                                picking_touch: true,
                            };
                        } else {
                            self.overlay = OverlayState::ProduceMenu {
                                produce_id,
                                selected_item: ci,
                                selected_touch,
                                picking_touch: false,
                            };
                        }
                        return;
                    }
                }

                let ok_x = px_x + 2.0 * (card_w + gap);
                let ok_y = px_y + card_h + 44.0 * scale;
                let ok_w = card_w;
                let ok_h = 110.0 * scale;
                if vx >= ok_x && vx <= ok_x + ok_w && vy >= ok_y && vy <= ok_y + ok_h {
                    self.play_system_se(SYSTEMSE_SELECT);
                    if !picking_touch && has_touch {
                        self.overlay = OverlayState::ProduceMenu {
                            produce_id,
                            selected_item,
                            selected_touch: 0,
                            picking_touch: true,
                        };
                    } else {
                        self.commit_produce_selection(produce_id, selected_item, selected_touch, has_touch);
                    }
                }
            }
            OverlayState::None => {}
        }
    }

    pub fn save_slot_rects(&self, slots_per_page: usize) -> Vec<(f32, f32, f32, f32)> {
        let sw = self.db.screen_width as f32;
        let sh = self.db.screen_height as f32;
        let slot_w = self.db.ui.save_slot_w.max(280) as f32;
        let slot_h = self.db.ui.save_slot_h.max(110) as f32;

        // Prefer exact button.dat cat 3 coordinates when non-zero.
        let mut rects = Vec::new();
        for b in self.db.ui.save_slot_buttons.iter().take(slots_per_page) {
            if b.x != 0 || b.y != 0 {
                rects.push((b.x as f32, b.y as f32, slot_w, slot_h));
            }
        }
        if rects.len() >= slots_per_page.min(4) {
            return rects;
        }
        // Clean 3x4 grid fallback if button.dat omitted slot positions
        let cols = 3usize;
        let rows = (slots_per_page + cols - 1) / cols;
        let pad_x = 24.0;
        let pad_y = 18.0;
        let w = (sw - pad_x * (cols as f32 + 1.0)) / cols as f32;
        let h = (sh - 130.0 - pad_y * (rows as f32 + 1.0)) / rows.max(1) as f32;
        (0..slots_per_page)
            .map(|i| {
                let c = i % cols;
                let r = i / cols;
                (
                    pad_x + c as f32 * (w + pad_x),
                    112.0 + r as f32 * (h + pad_y),
                    w,
                    h,
                )
            })
            .collect()
    }

    fn reset_config_defaults(&mut self) {
        let keep_cursor_mode = self.persistent.config.cursor_mode;
        let keep_cursor_speed = self.persistent.config.cursor_speed;
        self.persistent.config = Default::default();
        self.persistent.config.cursor_mode = keep_cursor_mode;
        self.persistent.config.cursor_speed = keep_cursor_speed;
        self.persistent.config.window_alpha = self.db.ui.default_window_alpha;
        for bx in &self.db.ui.button_ex {
            if bx.sys_flg >= 0 {
                self.persistent.system_flags.insert(bx.sys_flg, bx.default_val);
            }
        }
        self.sync_audio_volumes();
        self.saves.save_global(&self.persistent);
        self.show_info_message("デフォルト設定に戻しました", InfoMsgKind::Normal);
    }

    pub fn sync_audio_volumes(&self) {
        if let Ok(mut a) = self.audio.lock() {
            a.master_vol = self.persistent.config.master_vol;
            a.bgm_vol = self.persistent.config.bgm_vol;
            a.se_vol = self.persistent.config.se_vol;
            a.voice_vol = self.persistent.config.voice_vol;
            a.sys_se_vol = self.persistent.config.sys_vol;
            a.sys_voice_vol = self.persistent.config.sys_vol;
        }
    }

    // -------------------------------------------------------------------------
    // Save / Load Snapshots
    // -------------------------------------------------------------------------

    fn current_script_label_and_line(&self) -> (i32, i32) {
        let key = self.cur_script_name.to_ascii_lowercase();
        let Some(sc) = self.scripts.get(&key) else {
            return (0, 0);
        };
        let n_ins = sc.main.instruction_count();
        if n_ins == 0 {
            return (0, 0);
        }
        let bank_start = sc.main.bank_entry_pc(self.cur_bank).unwrap_or(0);
        let start_pc = self.pc.min(n_ins.saturating_sub(1));
        let mut label = 0i32;
        let mut line = 0i32;
        let mut p = start_pc;
        loop {
            let op = sc.main.code[p * 2];
            let arg = sc.main.code[p * 2 + 1];
            if label == 0 && op == 29 && arg > 0 {
                label = arg;
            }
            if line == 0 && op == 44 && arg > 0 {
                line = arg;
            }
            if (label != 0 && line != 0) || p <= bank_start {
                break;
            }
            p -= 1;
        }
        (label, line)
    }

    pub fn create_save_data(&self, slot: usize) -> SaveSlotData {
        let (ts_unix, ts_str) = SaveManager::now_timestamp();
        let (script_label, script_line) = self.current_script_label_and_line();
        let bgm_no = self.audio.lock().map(|a| a.current_bgm_no()).unwrap_or(-1);
        let excerpt = if !self.save_message_override.is_empty() {
            self.save_message_override.clone()
        } else {
            self.message.parsed.text.chars().take(64).collect()
        };
        let scene = SceneSnapshot {
            cur_plane: self.cur_plane,
            planes: self.planes.clone(),
            stands: self.stands.clone(),
            objects: self.objects.clone(),
            object_groups: self.object_groups.clone(),
            effects: self.effects.clone(),
            screen_blank_black: self.faded_out_black || self.effects.fade_level.value() <= 1.0,
            screen_blank_white: self.effects.flash_level.value() >= 99.0,
            window_open: self.message.window_open,
            window_type: self.message.window_type,
            window_pattern: self.message.window_pattern,
            last_char_no: self.message.char_no,
            last_stand_no: self.message.stand_no,
            last_face_file: self.message.face_file.clone(),
            last_raw_speaker: self.message.raw_speaker.clone(),
            last_raw_message: self.message.raw_message.clone(),
            face_visible: self.face_visible,
        };
        let call_stack = self
            .call_stack
            .iter()
            .filter(|f| f.user_func_id.is_none())
            .map(|f| SavedFrame {
                script_name: f.script_name.clone(),
                bank_no: f.bank_no,
                pc: f.pc,
                local_ints: f.int_vars.clone(),
                local_strs: f.str_vars.clone(),
                restore_vars: f.restore_vars,
            })
            .collect();
        SaveSlotData {
            slot,
            timestamp_unix: ts_unix,
            timestamp_str: ts_str,
            speaker: self.message.parsed.speaker.clone(),
            message_excerpt: excerpt,
            script_name: self.cur_script_name.clone(),
            bank_no: self.cur_bank,
            pc: self.pc,
            script_label,
            script_line,
            local_ints: self.cur_ints.clone(),
            local_strs: self.cur_strs.clone(),
            global_ints: self.global_ints.clone(),
            global_strs: self.global_strs.clone(),
            flags: self.flags.clone(),
            call_stack,
            bgm_no,
            event_no: self.event_no,
            player_names: self.player_names.clone(),
            player_name_changed: self.player_name_changed,
            custom_comment: String::new(),
            protected: false,
            consta_enabled: self.consta_enabled,
            consta_posts: self.consta_session_posts.clone(),
            scene,
        }
    }

    pub fn load_from_slot(&mut self, slot: usize) -> bool {
        let Some(data) = self.saves.load_slot(slot) else {
            return false;
        };
        if !self.restore_from_save_data(data) {
            return false;
        }
        let msg = if slot >= 144 {
            "クイックロードしました".to_owned()
        } else if slot >= 120 {
            format!("オートセーブ{}をロードしました", slot - 119)
        } else {
            format!("No.{}をロードしました", slot + 1)
        };
        self.show_info_message(msg, InfoMsgKind::Normal);
        true
    }

    pub fn restore_from_save_data(&mut self, data: SaveSlotData) -> bool {
        let Some(sc) = self.resolve_script(&data.script_name) else {
            return false;
        };
        self.clear_waits();
        self.overlay = OverlayState::None;
        self.waiting_choice = false;
        self.choices.clear();
        self.select_btn = SelectButtonState {
            hovered_obj: -1,
            ..Default::default()
        };
        self.cur_script_name = sc.name.clone();
        self.cur_user_func = None;
        self.cur_bank = data.bank_no;
        self.pc = data.pc;
        self.cur_ints = data.local_ints;
        self.cur_strs = data.local_strs;
        self.global_ints = data.global_ints;
        self.global_strs = data.global_strs;
        self.flags = data.flags;
        self.event_no = data.event_no;
        self.consta_enabled = data.consta_enabled;
        self.consta_session_posts = data.consta_posts;
        if data.player_names.iter().any(|s| !s.is_empty()) {
            self.player_names = data.player_names;
            self.player_name_changed = data.player_name_changed;
        }
        self.call_stack = data
            .call_stack
            .into_iter()
            .map(|f| CallFrame {
                script_name: f.script_name,
                user_func_id: None,
                int_vars: f.local_ints,
                str_vars: f.local_strs,
                pc: f.pc,
                bank_no: f.bank_no,
                restore_vars: f.restore_vars,
            })
            .collect();

        let sn = data.scene;
        self.cur_plane = sn.cur_plane;
        self.planes = sn.planes;
        self.stands = sn.stands;
        self.videos.stop_all();
        self.fullscreen_movie.active = false;
        self.objects = sn.objects;
        for obj in self.objects.values() {
            if let ObjectKind::Movie {
                file,
                volume,
                looping,
                ..
            } = &obj.kind
            {
                if let Some(loc) = self.vfs.locate_movie(file) {
                    self.videos.play_object(
                        video_key(obj.plane_id, obj.id),
                        loc,
                        Arc::clone(&self.audio),
                        *looping,
                        *volume,
                    );
                }
            }
        }
        self.object_groups = sn.object_groups;
        self.effects = sn.effects;
        self.faded_out_black = sn.screen_blank_black;
        self.face_visible = sn.face_visible;
        self.transition = ScreenTransition::default();

        self.message.window_open = sn.window_open;
        self.message.windowless_active = !sn.window_open && !sn.last_raw_message.is_empty();
        self.message.window_hidden_by_user = false;
        self.message.window_type = sn.window_type;
        self.message.window_pattern = sn.window_pattern;
        self.message.char_no = sn.last_char_no;
        self.message.stand_no = sn.last_stand_no;
        self.message.face_file = sn.last_face_file;
        self.message.raw_speaker = sn.last_raw_speaker.clone();
        self.message.raw_message = sn.last_raw_message.clone();
        self.message.parsed = format_message_with_names(
            &sn.last_raw_speaker,
            &sn.last_raw_message,
            &self.player_names,
            &self.player_name_changed,
        );
        self.message.revealed_chars = self.message.parsed.total_chars as f32;
        self.message.pause_timer_ms = 0.0;
        self.message.mid_wait_click = false;
        self.message.next_event_token_idx = self.message.parsed.tokens.len();
        self.message.instant_reveal_active = false;
        self.message.waiting_click = !self.message.parsed.text.is_empty();

        // Populate BackLog immediately on load (matches real Windows NeXAS when loading PC saves.)
        self.backlog.clear();
        if !self.message.parsed.text.is_empty() {
            let snap = self.create_save_data(0);
            self.backlog.push(BackLogEntry {
                speaker: self.message.parsed.speaker.clone(),
                text: self.message.parsed.text.clone(),
                voice_id: self.message.parsed.voice_id.clone(),
                face_file: self.message.face_file.clone(),
                char_no: self.message.char_no,
                snapshot: Some(Box::new(snap)),
            });
        }

        if data.bgm_no >= 0 {
            self.play_bgm_by_no(data.bgm_no, 100, 0, 100);
        } else if let Ok(mut a) = self.audio.lock() {
            a.stop_bgm();
        }
        true
    }

    // -------------------------------------------------------------------------
    // Audio Helpers
    // -------------------------------------------------------------------------

    pub fn has_foreground_movie_object(&self) -> bool {
        self.objects.values().any(|o| {
            !o.hidden
                && matches!(o.kind, ObjectKind::Movie { .. })
                && (o.attr & OBJATTR_BG_MOVIE) == 0
        })
    }

    pub fn is_movie_blocking(&self) -> bool {
        self.fullscreen_movie.active
            || self.wait_movie_obj_id != -2
            || (self.has_foreground_movie_object()
                && (self.wait_se != -2 || !self.menu_enabled || !self.message.window_open))
    }

    pub fn is_adv_menu_allowed(&self) -> bool {
        self.menu_enabled
            && self.input_enabled
            && !self.is_movie_blocking()
            && !self.select_btn.active
    }

    fn seed_title_movie_default_flags(
        vfs: &NexasVfs,
        db: &GameDatabase,
        mapper: &FuncMapper,
        system_flags: &mut HashMap<i32, i32>,
    ) {
        let script_name = if db.return_title_script.is_empty() {
            "title"
        } else {
            db.return_title_script.as_str()
        };
        let Some(nb) = vfs.read_script(script_name) else {
            return;
        };
        let Ok(sc) = NexasScript::parse(&nb.resolved_name, &nb.data, vfs.encoding()) else {
            return;
        };

        let scan_mod = |m: &nexas_script::ScriptModule, flags: &mut HashMap<i32, i32>| {
            let n = m.instruction_count();
            let mut has_movie = false;
            let mut has_visual = false;
            for pc in 0..n {
                if m.code[pc * 2] == 7 {
                    let raw = m.code[pc * 2 + 1] & 0xFFFF;
                    if (raw & 0x8000) == 0 {
                        match mapper.to_canonical(raw) {
                            FuncId::SetMovieObject => has_movie = true,
                            FuncId::SetVisualObject => has_visual = true,
                            _ => {}
                        }
                    }
                }
            }
            if !(has_movie && has_visual) {
                return;
            }
            let mut cmp_neg_flags = Vec::new();
            let mut vis_arg_flags = Vec::new();
            for pc in 2..n {
                if m.code[pc * 2] == 7 {
                    let raw = m.code[pc * 2 + 1] & 0xFFFF;
                    if (raw & 0x8000) == 0 && mapper.to_canonical(raw) == FuncId::GetSystemFlg {
                        if m.code[(pc - 2) * 2] == 0 && m.code[(pc - 1) * 2] == 5 {
                            let flg_idx = m.code[(pc - 2) * 2 + 1];
                            if !(0..1000).contains(&flg_idx) {
                                continue;
                            }
                            let win_end = (pc + 7).min(n);
                            let mut saw_zero = false;
                            let mut saw_neg1 = false;
                            for k in (pc + 1)..win_end {
                                let op = m.code[k * 2];
                                let arg = m.code[k * 2 + 1];
                                if op == 0 && arg == 0 {
                                    saw_zero = true;
                                } else if op == 0 && arg == -1 {
                                    saw_neg1 = true;
                                } else if ((op == 24 || op == 23) && saw_zero) || (op == 25 && saw_neg1) {
                                    cmp_neg_flags.push(flg_idx);
                                    break;
                                }
                            }
                            let vis_end = (pc + 18).min(n);
                            for k in (pc + 1)..vis_end {
                                if m.code[k * 2] == 7 {
                                    let r = m.code[k * 2 + 1] & 0xFFFF;
                                    if (r & 0x8000) == 0 && mapper.to_canonical(r) == FuncId::SetVisualObject {
                                        vis_arg_flags.push(flg_idx);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            for idx in cmp_neg_flags {
                if vis_arg_flags.contains(&idx) {
                    flags.entry(idx).or_insert(-1);
                }
            }
        };

        scan_mod(&sc.main, system_flags);
        for uf in sc.user_funcs.values() {
            scan_mod(uf, system_flags);
        }
    }

    /// Decode an audio asset without holding `self.audio` mutex (prevents multi-second audio/video
    /// stalls on Android when decoding long Ogg Vorbis tracks like BGM or 112s OP timer SE).
    fn load_decoded_audio(&self, file: &str) -> Option<crate::audio::DecodedAudio> {
        let nb = self.vfs.read_audio(file)?;
        if let Ok(mut a) = self.audio.lock() {
            if let Some(cached) = a.get_cached(&nb.resolved_name) {
                return Some(cached);
            }
        }
        let dec = crate::audio::DecodedAudio::decode(&nb.data)?;
        if let Ok(mut a) = self.audio.lock() {
            a.insert_cached(nb.resolved_name, dec.clone());
        }
        Some(dec)
    }

    pub fn play_system_se(&self, se_idx: i32) {
        let Some(fname) = self.db.ui.get_system_se(se_idx) else {
            return;
        };
        let Some(dec) = self.load_decoded_audio(fname) else {
            return;
        };
        if let Ok(mut a) = self.audio.lock() {
            a.play_system_se(dec);
        }
    }

    pub fn play_bgm_by_no(&mut self, bgm_no: i32, vol_pct: i32, fade_ms: i32, start_pct: i32) {
        let Some(def) = self.db.bgms.get(bgm_no as usize).cloned() else {
            return;
        };
        let was_unlocked = self.persistent.bgm_flags.insert(bgm_no, 1).is_some();
        if !was_unlocked {
            self.saves.save_global(&self.persistent);
        }
        let Some(dec) = self.load_decoded_audio(&def.file_base_name) else {
            return;
        };
        let final_vol = (vol_pct * def.volume) / 100;
        let loop_sample = def.loop_sample.max(0) as usize;
        if let Ok(mut a) = self.audio.lock() {
            a.play_bgm(bgm_no, dec, final_vol, loop_sample, fade_ms, start_pct);
        }
        // Config ADV "Tampilan Judul Lagu" (adv_disp_5): show BGM title toast when ON.
        if self.config_opt("adv_disp_5", 0) != 0 && !def.title.is_empty() {
            self.show_info_message(format!("♪ {}", def.title), InfoMsgKind::BgmTitle);
        }
    }

    pub fn play_voice_file(&self, file_or_id: &str) {
        self.play_voice_file_ex(file_or_id, false);
    }

    pub fn play_voice_file_ex(&self, file_or_id: &str, simultaneous: bool) {
        let trimmed = file_or_id.trim();
        if trimmed.is_empty() {
            return;
        }
        let dec = self
            .load_decoded_audio(trimmed)
            .or_else(|| self.load_decoded_audio(&format!("v{trimmed}")));
        let Some(dec) = dec else {
            return;
        };
        if let Ok(mut a) = self.audio.lock() {
            a.play_voice_ex(dec, 100, simultaneous);
        }
    }

    fn audio_stop_voice(&self) {
        if let Ok(mut a) = self.audio.lock() {
            a.stop_voice();
        }
    }

    // -------------------------------------------------------------------------
    // SelectButton callback execution
    // -------------------------------------------------------------------------

    fn dispatch_select_button_event(
        &mut self,
        action: i32,
        obj_no: i32,
        metrics: &mut dyn AssetMetrics,
    ) {
        let bank_no = self.select_btn.callback_bank;
        if bank_no < 0 || self.in_btn_callback {
            return;
        }
        let Some(sc) = self.scripts.get(&to_lower_ascii(&self.cur_script_name)).cloned() else {
            return;
        };
        if !sc.main.banks.contains_key(&bank_no) {
            return;
        }

        let saved_pc = self.pc;
        let saved_bank = self.cur_bank;
        let saved_uf = self.cur_user_func;
        let saved_val_i = self.val_int;
        let saved_val_s = self.val_str.clone();
        let saved_val_is_s = self.val_is_str;
        let saved_tmp_i = self.tmp_int;
        let saved_tmp_s = self.tmp_str.clone();
        let saved_tmp_is_s = self.tmp_is_str;
        let saved_call_len = self.call_stack.len();
        let saved_eval_len = self.eval_stack.len();
        let saved_param_len = self.param_stack.len();

        self.in_btn_callback = true;
        self.cb_exited_select = false;
        self.cb_return_val = -1;
        self.cur_user_func = None;
        self.jump_to_bank(&sc.main, bank_no, &[action, obj_no]);

        let mut guard = 0usize;
        while guard < 20_000 {
            guard += 1;
            let (op, arg) = {
                let Some(mod_) = self.current_module() else {
                    break;
                };
                if self.pc * 2 + 1 >= mod_.code.len() {
                    if self.call_stack.len() <= saved_call_len {
                        break;
                    }
                    self.return_from_frame(false);
                    continue;
                }
                let o = mod_.code[self.pc * 2];
                let a = mod_.code[self.pc * 2 + 1];
                if o == 28 && self.call_stack.len() == saved_call_len {
                    break;
                }
                self.pc += 1;
                (o, a)
            };
            self.execute_op(op, arg, false, metrics);
            if self.cb_exited_select {
                break;
            }
        }

        self.in_btn_callback = false;
        self.call_stack.truncate(saved_call_len);
        self.eval_stack.truncate(saved_eval_len);
        self.param_stack.truncate(saved_param_len);
        self.pc = saved_pc;
        self.cur_bank = saved_bank;
        self.cur_user_func = saved_uf;
        self.tmp_int = saved_tmp_i;
        self.tmp_str = saved_tmp_s;
        self.tmp_is_str = saved_tmp_is_s;

        if self.cb_exited_select {
            // Preserve `is_button` on objects so buttons remain active after returning from Load/Config.
            self.select_btn.active = false;
            self.val_int = self.cb_return_val;
            self.val_is_str = false;
        } else if action == SELECTBUTTON_SELECT {
            // Standard NeXAS behavior: SELECTBUTTON_SELECT always completes SelectButton and returns obj_no.
            self.select_btn.active = false;
            self.val_int = obj_no;
            self.val_is_str = false;
        } else if action == SELECTBUTTON_CANCEL || action == SELECTBUTTON_TIMELIMIT {
            self.select_btn.active = false;
            self.val_int = -1;
            self.val_is_str = false;
        } else {
            self.val_int = saved_val_i;
            self.val_str = saved_val_s;
            self.val_is_str = saved_val_is_s;
        }
    }

    // -------------------------------------------------------------------------
    // Bytecode Execution (All 74 NeXAS Opcodes)
    // -------------------------------------------------------------------------

    fn run_init_code(
        &mut self,
        mod_: &ScriptModule,
        int_vars: &mut Vec<i32>,
        str_vars: &mut Vec<String>,
    ) {
        let mut dummy_metrics = NullMetrics;
        let saved_ints = std::mem::replace(&mut self.cur_ints, std::mem::take(int_vars));
        let saved_strs = std::mem::replace(&mut self.cur_strs, std::mem::take(str_vars));
        let saved_pc = self.pc;
        let code = &mod_.init_code;
        let n = code.len() / 2;
        self.pc = 0;
        let mut guard = 0usize;
        while self.pc < n && guard < 50_000 {
            guard += 1;
            let op = code[self.pc * 2];
            let arg = code[self.pc * 2 + 1];
            self.pc += 1;
            self.execute_op_with_strs(op, arg, true, &mod_.strs, &mut dummy_metrics);
        }
        *int_vars = std::mem::replace(&mut self.cur_ints, saved_ints);
        *str_vars = std::mem::replace(&mut self.cur_strs, saved_strs);
        self.pc = saved_pc;
    }

    fn execute_op(&mut self, op: i32, arg: i32, in_init: bool, metrics: &mut dyn AssetMetrics) {
        let strs_opt = self.current_module().map(|m| m.strs.clone());
        let strs = strs_opt.unwrap_or_default();
        self.execute_op_with_strs(op, arg, in_init, &strs, metrics);
    }

    fn resolve_reg_str(&mut self, r_int: i32, r_str: &str, r_is_str: bool, strs: &[String]) -> String {
        if r_is_str {
            r_str.to_owned()
        } else if (r_int as u32 & 0x8000_0000) != 0 && (r_int & 0x3FFF_FFFF) < 65536 {
            self.get_str_var(r_int)
        } else if r_int >= 0 {
            strs.get(r_int as usize).cloned().unwrap_or_default()
        } else {
            String::new()
        }
    }

    fn execute_op_with_strs(
        &mut self,
        op: i32,
        arg: i32,
        in_init: bool,
        strs: &[String],
        metrics: &mut dyn AssetMetrics,
    ) {
        match op {
            0 => {
                self.val_int = arg;
                self.val_is_str = false;
            }
            4 => {
                if arg == 1 {
                    let (r_int, r_str, r_is_str) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                    let s = self.resolve_reg_str(r_int, &r_str, r_is_str, strs);
                    self.eval_stack.push(StackVal {
                        int_val: self.tmp_int,
                        str_val: s,
                        is_str: self.tmp_is_str,
                        is_relative: false,
                    });
                } else {
                    let (r_int, r_str, r_is_str) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let s = self.resolve_reg_str(r_int, &r_str, r_is_str, strs);
                    self.eval_stack.push(StackVal {
                        int_val: self.val_int,
                        str_val: s,
                        is_str: self.val_is_str,
                        is_relative: false,
                    });
                }
            }
            5 => {
                if arg == 1 {
                    let (r_int, r_str, r_is_str) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let s = self.resolve_reg_str(r_int, &r_str, r_is_str, strs);
                    self.param_stack.push(StackVal {
                        int_val: 0,
                        str_val: s,
                        is_str: true,
                        is_relative: false,
                    });
                } else {
                    self.param_stack.push(StackVal {
                        int_val: self.val_int,
                        str_val: String::new(),
                        is_str: false,
                        is_relative: false,
                    });
                }
            }
            6 => {
                let sv = self.eval_stack.pop().unwrap_or_default();
                if arg == 1 {
                    self.tmp_int = sv.int_val;
                    self.tmp_str = sv.str_val;
                    self.tmp_is_str = sv.is_str;
                } else {
                    self.val_int = sv.int_val;
                    self.val_str = sv.str_val;
                    self.val_is_str = sv.is_str;
                }
            }
            7 => {
                let argc = ((arg as u32) >> 16) as usize;
                let raw_id = arg & 0xFFFF;
                let mut args = vec![StackVal::default(); argc];
                for i in (0..argc).rev() {
                    let p_key = self.param_stack.len();
                    let min_c = self.param_min_clamps.remove(&p_key);
                    let max_c = self.param_max_clamps.remove(&p_key);
                    let is_rel = self.param_is_relative.remove(&p_key).unwrap_or(false);
                    if let Some(mut v) = self.param_stack.pop() {
                        if !v.is_str {
                            if let Some(mn) = min_c {
                                if v.int_val < mn {
                                    v.int_val = mn;
                                }
                            }
                            if let Some(mx) = max_c {
                                if v.int_val > mx {
                                    v.int_val = mx;
                                }
                            }
                            v.is_relative = is_rel;
                        }
                        args[i] = v;
                    }
                }
                if (raw_id & 0x8000) != 0 {
                    if !in_init {
                        self.invoke_user_func(raw_id & 0x7FFF, &args);
                    }
                } else {
                    let canon = self.mapper.to_canonical(raw_id);
                    self.invoke_builtin(canon, &args, metrics);
                }
            }
            8 => {
                let var_idx = self.val_int;
                if (var_idx as u32 & 0x8000_0000) != 0 {
                    self.val_str = self.get_str_var(var_idx);
                    self.val_int = 0;
                    self.val_is_str = true;
                } else {
                    self.val_int = self.get_int_var(var_idx);
                    self.val_is_str = false;
                }
            }
            9 => {
                if arg == 1 {
                    let (ti, ts, tis) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                    let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let a = self.resolve_reg_str(ti, &ts, tis, strs);
                    let b = self.resolve_reg_str(vi, &vs, vis, strs);
                    self.val_str = format!("{a}{b}");
                    self.val_is_str = true;
                } else {
                    self.val_int = self.tmp_int.wrapping_add(self.val_int);
                    self.val_is_str = false;
                }
            }
            10 => {
                self.val_int = self.tmp_int.wrapping_sub(self.val_int);
                self.val_is_str = false;
            }
            11 => {
                self.val_int = self.tmp_int.wrapping_mul(self.val_int);
                self.val_is_str = false;
            }
            12 => {
                self.val_int = if self.val_int != 0 {
                    self.tmp_int.wrapping_div(self.val_int)
                } else {
                    0
                };
                self.val_is_str = false;
            }
            13 => {
                self.val_int = if self.val_int != 0 {
                    self.tmp_int.wrapping_rem(self.val_int)
                } else {
                    0
                };
                self.val_is_str = false;
            }
            14 => {
                if arg == -1 {
                    let dst = self.val_int;
                    if (dst as u32 & 0x8000_0000) != 0 {
                        let (ti, ts, tis) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                        let s = self.resolve_reg_str(ti, &ts, tis, strs);
                        self.set_str_var(dst, s.clone());
                        self.val_str = s;
                        self.val_is_str = true;
                    } else {
                        self.set_int_var(dst, self.tmp_int);
                        self.val_int = self.tmp_int;
                        self.val_is_str = false;
                    }
                } else if (arg as u32 & 0x8000_0000) != 0 {
                    let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let s = self.resolve_reg_str(vi, &vs, vis, strs);
                    self.set_str_var(arg, s.clone());
                    self.val_str = s;
                    self.val_is_str = true;
                } else {
                    self.set_int_var(arg, self.val_int);
                    self.val_is_str = false;
                }
            }
            15 => {
                self.val_int = i32::from(self.tmp_int != 0 || self.val_int != 0);
                self.val_is_str = false;
            }
            16 => {
                self.val_int = i32::from(self.tmp_int != 0 && self.val_int != 0);
                self.val_is_str = false;
            }
            17 => {
                self.val_int = self.tmp_int | self.val_int;
                self.val_is_str = false;
            }
            18 => {
                self.val_int = self.tmp_int & self.val_int;
                self.val_is_str = false;
            }
            19 => {
                self.val_int = self.tmp_int ^ self.val_int;
                self.val_is_str = false;
            }
            20 => {
                self.val_int = !self.val_int;
                self.val_is_str = false;
            }
            21 => {
                self.val_int = i32::from(self.tmp_int >= self.val_int);
                self.val_is_str = false;
            }
            22 => {
                self.val_int = i32::from(self.tmp_int <= self.val_int);
                self.val_is_str = false;
            }
            23 => {
                self.val_int = i32::from(self.tmp_int > self.val_int);
                self.val_is_str = false;
            }
            24 => {
                self.val_int = i32::from(self.tmp_int < self.val_int);
                self.val_is_str = false;
            }
            25 => {
                self.val_int = if arg == 1 || (self.tmp_is_str && self.val_is_str) {
                    let (ti, ts, tis) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                    let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let a = self.resolve_reg_str(ti, &ts, tis, strs);
                    let b = self.resolve_reg_str(vi, &vs, vis, strs);
                    i32::from(a == b)
                } else {
                    i32::from(self.tmp_int == self.val_int)
                };
                self.val_is_str = false;
            }
            26 => {
                self.val_int = if arg == 1 || (self.tmp_is_str && self.val_is_str) {
                    let (ti, ts, tis) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                    let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let a = self.resolve_reg_str(ti, &ts, tis, strs);
                    let b = self.resolve_reg_str(vi, &vs, vis, strs);
                    i32::from(a != b)
                } else {
                    i32::from(self.tmp_int != self.val_int)
                };
                self.val_is_str = false;
            }
            27 | 29 | 44 => {}
            28 => {
                if !in_init && !self.return_from_frame(false) {
                    if let Some(m) = self.current_module() {
                        self.pc = m.instruction_count();
                    }
                }
            }
            34 => {
                let idx = if arg == -1 { self.val_int } else { arg };
                let v = self.get_int_var(idx).wrapping_add(1);
                self.set_int_var(idx, v);
            }
            35 => {
                let idx = if arg == -1 { self.val_int } else { arg };
                let v = self.get_int_var(idx).wrapping_sub(1);
                self.set_int_var(idx, v);
            }
            43 => {
                self.val_int = i32::from(self.val_int == 0);
                self.val_is_str = false;
            }
            45 => {
                self.val_int = self.tmp_int.wrapping_shr((self.val_int & 31) as u32);
                self.val_is_str = false;
            }
            46 => {
                self.val_int = self.tmp_int.wrapping_shl((self.val_int & 31) as u32);
                self.val_is_str = false;
            }
            47 => {
                self.val_int = ((self.tmp_int as u32).wrapping_shr((self.val_int & 31) as u32)) as i32;
                self.val_is_str = false;
            }
            48 => {
                let (idx, use_tmp) = if arg == -1 { (self.val_int, true) } else { (arg, false) };
                if (idx as u32 & 0x8000_0000) != 0 {
                    let mut s = self.get_str_var(idx);
                    let rhs = if use_tmp {
                        let (ti, ts, tis) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                        self.resolve_reg_str(ti, &ts, tis, strs)
                    } else {
                        let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                        self.resolve_reg_str(vi, &vs, vis, strs)
                    };
                    s.push_str(&rhs);
                    self.set_str_var(idx, s.clone());
                    self.val_str = s;
                    self.val_is_str = true;
                } else {
                    let rhs = if use_tmp { self.tmp_int } else { self.val_int };
                    let nv = self.get_int_var(idx).wrapping_add(rhs);
                    self.set_int_var(idx, nv);
                    self.val_int = nv;
                    self.val_is_str = false;
                }
            }
            49..=58 => {
                let (idx, rhs) = if arg == -1 {
                    (self.val_int, self.tmp_int)
                } else {
                    (arg, self.val_int)
                };
                let lhs = self.get_int_var(idx);
                let nv = match op {
                    49 => lhs.wrapping_sub(rhs),
                    50 => lhs.wrapping_mul(rhs),
                    51 => if rhs != 0 { lhs.wrapping_div(rhs) } else { 0 },
                    52 => if rhs != 0 { lhs.wrapping_rem(rhs) } else { 0 },
                    53 => lhs | rhs,
                    54 => lhs & rhs,
                    55 => lhs ^ rhs,
                    56 => lhs.wrapping_shr((rhs & 31) as u32),
                    57 => lhs.wrapping_shl((rhs & 31) as u32),
                    58 => ((lhs as u32).wrapping_shr((rhs & 31) as u32)) as i32,
                    _ => lhs,
                };
                self.set_int_var(idx, nv);
                self.val_int = nv;
                self.val_is_str = false;
            }
            63 => {
                if arg == 1 {
                    self.tmp_str = self.tmp_int.to_string();
                    self.tmp_is_str = true;
                } else {
                    self.val_str = self.val_int.to_string();
                    self.val_is_str = true;
                }
            }
            64 => {
                if !in_init {
                    if arg != 0 {
                        let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                        self.val_str = self.resolve_reg_str(vi, &vs, vis, strs);
                        self.val_is_str = true;
                    }
                    self.return_from_frame(true);
                }
            }
            65 => {
                self.pc = (arg + 1).max(0) as usize;
            }
            66 => {
                if self.val_int == 0 {
                    self.pc = (arg + 1).max(0) as usize;
                }
            }
            67 => {
                if self.val_int != 0 {
                    self.pc = (arg + 1).max(0) as usize;
                }
            }
            68 => {
                if arg == 1 {
                    let (ti, ts, tis) = (self.tmp_int, self.tmp_str.clone(), self.tmp_is_str);
                    let s = self.resolve_reg_str(ti, &ts, tis, strs);
                    self.tmp_int = parse_c_int(&s);
                    self.tmp_is_str = false;
                } else {
                    let (vi, vs, vis) = (self.val_int, self.val_str.clone(), self.val_is_str);
                    let s = self.resolve_reg_str(vi, &vs, vis, strs);
                    self.val_int = parse_c_int(&s);
                    self.val_is_str = false;
                }
            }
            71 => {
                let key = self.param_stack.len();
                self.param_min_clamps.insert(key, self.val_int);
            }
            72 => {
                let key = self.param_stack.len();
                self.param_max_clamps.insert(key, self.val_int);
            }
            73 => {
                let key = self.param_stack.len();
                self.param_is_relative.insert(key, self.val_int != 0);
            }
            // Verified NOOP slots in 69/73/74-opcode VM (1..3, 30..33, 36..42, 59..62, 69..70)
            _ => {}
        }
    }

    fn invoke_user_func(&mut self, uf_id: i32, args: &[StackVal]) {
        let key = to_lower_ascii(&self.cur_script_name);
        let Some(sc) = self.scripts.get(&key).cloned() else {
            return;
        };
        let Some(uf_mod) = sc.user_funcs.get(&uf_id) else {
            return;
        };
        self.call_stack.push(CallFrame {
            script_name: self.cur_script_name.clone(),
            user_func_id: self.cur_user_func,
            int_vars: std::mem::take(&mut self.cur_ints),
            str_vars: std::mem::take(&mut self.cur_strs),
            pc: self.pc,
            bank_no: self.cur_bank,
            restore_vars: true,
        });
        self.cur_user_func = Some(uf_id);
        self.cur_ints = vec![0; uf_mod.int_var_names.len().max(args.len()).max(8)];
        self.cur_strs = vec![String::new(); uf_mod.str_var_names.len().max(args.len()).max(8)];
        if !uf_mod.init_code.is_empty() {
            let mut iv = std::mem::take(&mut self.cur_ints);
            let mut sv = std::mem::take(&mut self.cur_strs);
            self.run_init_code(uf_mod, &mut iv, &mut sv);
            self.cur_ints = iv;
            self.cur_strs = sv;
        }
        let mut islot = 0usize;
        let mut sslot = 0usize;
        for a in args {
            if a.is_str {
                if sslot < self.cur_strs.len() {
                    self.cur_strs[sslot] = a.str_val.clone();
                    sslot += 1;
                }
            } else if islot < self.cur_ints.len() {
                self.cur_ints[islot] = a.int_val;
                islot += 1;
            }
        }
        self.pc = 0;
    }

    fn return_from_frame(&mut self, preserve_val: bool) -> bool {
        let Some(fr) = self.call_stack.pop() else {
            return false;
        };
        let saved_i = self.val_int;
        let saved_s = self.val_str.clone();
        let saved_is_s = self.val_is_str;
        self.cur_script_name = fr.script_name;
        self.cur_user_func = fr.user_func_id;
        if fr.restore_vars {
            self.cur_ints = fr.int_vars;
            self.cur_strs = fr.str_vars;
        }
        self.pc = fr.pc;
        self.cur_bank = fr.bank_no;
        if preserve_val {
            self.val_int = saved_i;
            self.val_str = saved_s;
            self.val_is_str = saved_is_s;
        }
        true
    }

    fn get_int_var(&mut self, idx: i32) -> i32 {
        let g = (idx & 0x3FFF_FFFF) as usize;
        if g >= 65536 {
            return 0;
        }
        if (idx as u32 & 0x4000_0000) != 0 {
            if g >= self.global_ints.len() {
                self.global_ints.resize(g + 32, 0);
            }
            self.global_ints[g]
        } else if idx >= 0 {
            self.cur_ints.get(idx as usize).copied().unwrap_or(0)
        } else {
            0
        }
    }

    fn set_int_var(&mut self, idx: i32, val: i32) {
        let g = (idx & 0x3FFF_FFFF) as usize;
        if g >= 65536 {
            return;
        }
        if (idx as u32 & 0x4000_0000) != 0 {
            if g >= self.global_ints.len() {
                self.global_ints.resize(g + 32, 0);
            }
            self.global_ints[g] = val;
        } else if idx >= 0 {
            let u = idx as usize;
            if u >= self.cur_ints.len() {
                self.cur_ints.resize(u + 16, 0);
            }
            self.cur_ints[u] = val;
        }
    }

    fn get_str_var(&mut self, idx: i32) -> String {
        let raw = (idx & 0x3FFF_FFFF) as usize;
        if raw >= 65536 {
            return String::new();
        }
        if (idx as u32 & 0x4000_0000) != 0 {
            if raw >= self.global_strs.len() {
                self.global_strs.resize(raw + 16, String::new());
            }
            self.global_strs[raw].clone()
        } else {
            self.cur_strs.get(raw).cloned().unwrap_or_default()
        }
    }

    fn set_str_var(&mut self, idx: i32, val: String) {
        let raw = (idx & 0x3FFF_FFFF) as usize;
        if raw >= 65536 {
            return;
        }
        if (idx as u32 & 0x4000_0000) != 0 {
            if raw >= self.global_strs.len() {
                self.global_strs.resize(raw + 16, String::new());
            }
            self.global_strs[raw] = val;
        } else {
            if raw >= self.cur_strs.len() {
                self.cur_strs.resize(raw + 16, String::new());
            }
            self.cur_strs[raw] = val;
        }
    }

    fn start_transition(
        &mut self,
        kind: TransitionKind,
        raw_time: i32,
        rule_no_and_flags: i32,
        no_wait: i32,
        needs_prev: bool,
    ) {
        let tr = ScreenTransition {
            kind,
            rule_no: rule_no_and_flags & 0xFFFF,
            rule_flags: rule_no_and_flags & !0xFFFF,
            need_capture_prev: needs_prev,
            param: rule_no_and_flags & 0xFFFF,
            dir_in: rule_no_and_flags & 0xFFFF,
            ..ScreenTransition::default()
        };
        self.start_transition_full(tr, raw_time, no_wait);
    }

    fn start_transition_full(&mut self, mut tr: ScreenTransition, raw_time: i32, no_wait: i32) {
        let (dur, speed_flags) = decode_nexas_time(raw_time);
        let spd = if self.effect_speed_enabled {
            // Config DISPLAY effect_speed slider (0.0=slow 2x, 0.5=normal 1.0x, 1.0=fast 0.4x)
            (1.6 - self.persistent.config.effect_speed.clamp(0.0, 1.0) * 1.2).clamp(0.3, 2.0)
        } else {
            1.0
        };
        let dur = if self.fast_forward_waits || self.skip_mode || self.ctrl_held {
            0.0
        } else {
            (dur * spd).min(4000.0)
        };
        if dur <= 0.0 {
            self.transition.kind = tr.kind;
            self.finish_transition();
            return;
        }
        tr.elapsed_ms = 0.0;
        tr.duration_ms = dur;
        tr.speed_flags = speed_flags;
        self.transition = tr;
        if no_wait == 0 {
            self.wait_transition = true;
        }
    }

    // -------------------------------------------------------------------------
    // Builtin Function Dispatcher (Exact protdef.h Parameter Indices)
    // -------------------------------------------------------------------------

    fn invoke_builtin(&mut self, id: FuncId, args: &[StackVal], metrics: &mut dyn AssetMetrics) {
        let ai = |i: usize, def: i32| -> i32 { args.get(i).map(|v| v.int_val).unwrap_or(def) };
        let is_rel = |i: usize| -> bool { args.get(i).is_some_and(|v| v.is_relative) };
        let rel_val = |tw: &Tween, idx: usize, val: i32, task: i32| -> f32 {
            if is_rel(idx) {
                (if task != 0 { tw.final_target() } else { tw.value() }) + val as f32
            } else {
                val as f32
            }
        };
        let astr = |i: usize| -> String {
            args.get(i)
                .map(|v| v.str_val.clone())
                .unwrap_or_default()
        };

        match id {
            FuncId::Unmapped | FuncId::Dummy | FuncId::Loading | FuncId::DebugOut
            | FuncId::EnableCheckAlready | FuncId::DisableCheckAlready
            | FuncId::EnableSkip | FuncId::DisableSkip
            | FuncId::EnableJumpBack | FuncId::DisableJumpBack
            | FuncId::EnableJumpNext | FuncId::DisableJumpNext
            | FuncId::WarningSkipScenarioEnd
            | FuncId::EnablePaperTeaterMode | FuncId::DisablePaperTeaterMode
            | FuncId::EnableMouseGesture | FuncId::DisableMouseGesture
            | FuncId::StartMouseCrossKey | FuncId::EndMouseCrossKey
            | FuncId::StartGamePadVibration | FuncId::StopGamePadVibration
            | FuncId::SetEventInfo | FuncId::DelEventInfo
            | FuncId::SetEventName | FuncId::SetVoiceChar | FuncId::SetVoiceVolume
            | FuncId::SetSaveTag | FuncId::SetSaveThumbnail | FuncId::ShellExecute
            | FuncId::ReserveNovelNewLine | FuncId::TipsMenu
            | FuncId::UnlockTrophy | FuncId::ResetTrophy
            | FuncId::PermitVideoRecord | FuncId::ProhibitVideoRecord => {}

            FuncId::SetLanguageConfigUI => {
                let lid = ai(0, 1).max(1);
                if self.persistent.config.ui_language != lid {
                    self.persistent.config.ui_language = lid;
                    self.pending_ui_language_reload = Some(lid);
                    self.saves.save_global(&self.persistent);
                }
            }
            FuncId::SetLanguageSaveScript => {
                self.persistent.config.script_language = ai(0, 1).max(1);
                self.saves.save_global(&self.persistent);
            }

            FuncId::EnableEffectSpeed => self.effect_speed_enabled = true,
            FuncId::DisableEffectSpeed => self.effect_speed_enabled = false,
            FuncId::AddBackStatus => {
                // Record checkpoint into backlog if a message is provided (e.g. "最初に戻りました")
                let label = clean_inline_with_names(
                    &astr(1),
                    &self.player_names,
                    &self.player_name_changed,
                );
                if !label.is_empty() && self.backlog.is_empty() {
                    let snap = self.create_save_data(999);
                    self.backlog.push(BackLogEntry {
                        speaker: String::new(),
                        text: label,
                        voice_id: String::new(),
                        face_file: String::new(),
                        char_no: -1,
                        snapshot: Some(Box::new(snap)),
                    });
                }
            }

            FuncId::PlayerNameInit => {
                self.player_names = self.db.ui.player_name.defaults.clone();
                self.player_name_changed = [false; 3];
                self.persistent.player_names = self.player_names.clone();
                self.persistent.player_name_changed = self.player_name_changed;
            }
            FuncId::PlayerNameMenu => {
                let se = ai(0, -1);
                if se >= 0 {
                    self.play_system_se(se);
                }
                self.auto_mode = false;
                self.skip_mode = false;
                self.pending_text_edit = None;
                self.overlay = OverlayState::PlayerNameMenu {
                    active_field: 0,
                    seiza_open: false,
                };
            }

            FuncId::InitSystem => {}
            FuncId::InitStatus => {
                self.planes.clear();
                self.planes.insert(0, PlaneState::default());
                self.cur_plane = 0;
                self.stands.clear();
                self.videos.stop_all();
                self.fullscreen_movie.active = false;
                self.wait_movie_obj_id = -2;
                self.wait_movie_can_skip = false;
                self.wait_se = -2;
                self.wait_se_can_skip = false;
                self.auto_mode = false;
                self.skip_mode = false;
                self.backlog.clear();
                self.objects.clear();
                self.object_groups.clear();
                self.effects = ScreenEffects::default();
                self.effects.zoom_cx = Tween::constant(self.db.screen_width as f32 * 0.5);
                self.effects.zoom_cy = Tween::constant(self.db.screen_height as f32 * 0.5);
                self.transition = ScreenTransition::default();
                self.message = MessageState::default();
                self.choices.clear();
                self.last_choice_rects.clear();
                self.waiting_choice = false;
                self.consta_enabled = false;
                self.consta_session_posts.clear();
                self.touch_hold_hud.active = false;
                self.select_btn = SelectButtonState {
                    hovered_obj: -1,
                    ..Default::default()
                };
                self.face_visible = true;
                self.flags.clear();
                if let Ok(mut a) = self.audio.lock() {
                    a.stop_all();
                }
            }
            FuncId::Exit => {
                self.exit_requested = true;
            }
            FuncId::PlayMovie => {
                let movie = astr(0);
                let vol = ai(1, 100);
                let _pos = ai(2, 0);
                let can_skip = ai(3, 1) != 0;
                let bg_r = ai(5, 0).clamp(0, 255) as u8;
                let bg_g = ai(6, 0).clamp(0, 255) as u8;
                let bg_b = ai(7, 0).clamp(0, 255) as u8;
                if let Some(loc) = self.vfs.locate_movie(&movie) {
                    self.videos
                        .play_fullscreen(loc, Arc::clone(&self.audio), vol);
                    self.fullscreen_movie = FullscreenMovieState {
                        active: true,
                        file: movie,
                        can_skip,
                        volume: vol,
                        bg_rgb: [bg_r, bg_g, bg_b],
                    };
                } else {
                    log::warn!("PlayMovie asset not found: {movie}");
                }
            }
            FuncId::Random => {
                let max = ai(0, 1);
                let r = if max > 0 {
                    (Self::next_rand_u64(&mut self.rng_state) % max as u64) as i32
                } else {
                    0
                };
                self.val_int = r;
                self.val_is_str = false;
            }
            FuncId::Wait => {
                let raw_time = ai(0, 0);
                let no_skip = ai(1, 0) != 0;
                if raw_time == -1 {
                    if !self.fast_forward_waits && !self.skip_mode && !self.ctrl_held {
                        self.wait_click_only = true;
                        self.wait_no_skip = no_skip;
                    }
                } else {
                    let (dur, _) = decode_nexas_time(raw_time);
                    if dur > 0.0 && !self.fast_forward_waits && !self.skip_mode && !self.ctrl_held {
                        self.wait_timer_ms = dur.min(10_000.0);
                        self.wait_no_skip = no_skip;
                    }
                }
            }
            FuncId::IsAuth | FuncId::IsUseDirectX => {
                self.val_int = 1;
                self.val_is_str = false;
            }
            FuncId::GetSystemTime => {
                self.val_int = 0;
                self.val_is_str = false;
            }
            FuncId::GetScriptJumpFileName => {
                self.val_str.clear();
                self.val_is_str = true;
            }
            FuncId::GetScriptJumpBankNo => {
                self.val_int = 0;
                self.val_is_str = false;
            }

            // Menus & Saves
            FuncId::ShowMenu => self.menu_enabled = true,
            FuncId::HideMenu => self.menu_enabled = false,
            FuncId::EnableSave => self.save_enabled = true,
            FuncId::DisableSave => {
                self.save_enabled = false;
                self.save_disabled_msg = astr(0);
            }
            FuncId::EnableReturnTitle => self.return_title_enabled = true,
            FuncId::DisableReturnTitle => self.return_title_enabled = false,
            FuncId::SaveMenu => {
                self.overlay = OverlayState::SaveMenu {
                    page: 0,
                    tool_mode: SaveToolMode::Normal,
                    move_src: None,
                };
            }
            FuncId::LoadMenu => {
                self.overlay = OverlayState::LoadMenu {
                    page: 0,
                    tool_mode: SaveToolMode::Normal,
                    move_src: None,
                };
            }
            FuncId::ConfigMenu => self.overlay = OverlayState::ConfigMenu { tab: 0 },
            FuncId::BackLogMenu => self.overlay = OverlayState::BackLog { scroll: 0 },
            FuncId::ExtraMode => {
                if !self.has_any_extra_unlocked() {
                    self.play_system_se(SYSTEMSE_FAIL);
                    self.show_info_message(
                        "おまけモードはまだ開放されていません",
                        InfoMsgKind::Error,
                    );
                } else {
                    let mode_bits = ai(0, 1);
                    let mode = if (mode_bits & 2) != 0 && (mode_bits & 1) == 0 {
                        1
                    } else {
                        0
                    };
                    self.enter_extra_mode(mode);
                }
            }
            FuncId::SaveGame => {
                let slot = ai(0, 0).max(0) as usize;
                let data = self.create_save_data(slot);
                let ok = self.saves.save_slot(&data, None);
                self.val_int = i32::from(ok);
                self.val_is_str = false;
            }
            FuncId::LoadGame => {
                let slot = ai(0, 0).max(0) as usize;
                let ok = self.load_from_slot(slot);
                self.val_int = i32::from(ok);
                self.val_is_str = false;
            }
            FuncId::AutoSave => {
                let slot = 120 + ai(0, 0).clamp(0, 23) as usize;
                let data = self.create_save_data(slot);
                if self.saves.save_slot(&data, None) {
                    self.persistent.last_saved_slot = Some(slot);
                    self.saves.save_global(&self.persistent);
                    self.show_info_message("オートセーブしました", InfoMsgKind::Normal);
                }
            }
            FuncId::AutoLoad => {
                self.val_int = 0;
                self.val_is_str = false;
            }
            FuncId::CanAutoLoad => {
                self.val_int = 0;
                self.val_is_str = false;
            }
            FuncId::SetSaveMessage => self.save_message_override = astr(0),
            FuncId::IsEnableAutoSave => {
                self.val_int = 1;
                self.val_is_str = false;
            }
            FuncId::IsExistSave => {
                // protdef.h:347: IsExistSave(save_no: -1=any, 0..=slot; save_type: 0=normal, 1=auto, 2=quick)
                let save_no = ai(0, -1);
                let save_type = ai(1, 0);
                let (base, count) = match save_type {
                    1 => (120usize, 24usize),
                    2 => (144usize, 12usize),
                    _ => (0usize, 120usize),
                };
                let exists = if save_no < 0 {
                    (base..base + count).any(|s| self.saves.has_slot(s))
                } else {
                    self.saves.has_slot(base + save_no as usize)
                };
                self.val_int = i32::from(exists);
                self.val_is_str = false;
            }

            // Config Data Tables
            FuncId::SetConfigData => {
                let idx = ai(0, 0);
                let fname = astr(1);
                if let Some(tab) = GameDatabase::load_table(&self.vfs, &fname) {
                    self.config_tables.insert(idx, tab);
                    self.val_int = 1;
                } else {
                    self.val_int = 0;
                }
                self.val_is_str = false;
            }
            FuncId::DelConfigData => {
                self.config_tables.remove(&ai(0, 0));
            }
            FuncId::GetConfigDataInt => {
                let (idx, row, col) = (ai(0, 0), ai(1, 0), ai(2, 0));
                self.val_int = self
                    .config_tables
                    .get(&idx)
                    .map(|t| t.get_int(row.max(0) as usize, col.max(0) as usize, 0))
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetConfigDataString => {
                let (idx, row, col) = (ai(0, 0), ai(1, 0), ai(2, 0));
                self.val_str = self
                    .config_tables
                    .get(&idx)
                    .map(|t| t.get_string(row.max(0) as usize, col.max(0) as usize, ""))
                    .unwrap_or_default();
                self.val_is_str = true;
            }
            FuncId::GetConfigDataCount => {
                let idx = ai(0, 0);
                self.val_int = self
                    .config_tables
                    .get(&idx)
                    .map(|t| t.row_count() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }

            // Files & Font
            FuncId::IsExistFile => {
                let f = astr(0);
                self.val_int = i32::from(
                    self.vfs.exists(&f)
                        || self.vfs.read_image(&f).is_some()
                        || self.vfs.read_audio(&f).is_some(),
                );
                self.val_is_str = false;
            }
            FuncId::GetFileSize => {
                let f = astr(0);
                self.val_int = self.vfs.file_size(&f).unwrap_or(0) as i32;
                self.val_is_str = false;
            }
            FuncId::GetExeFileName => {
                self.val_str = self.db.exe_file_name.clone();
                self.val_is_str = true;
            }
            FuncId::GetAnimeMax => {
                self.val_int = metrics.spm_anim_count(&astr(0));
                self.val_is_str = false;
            }
            FuncId::GetCharCode => {
                let s = astr(0);
                let idx = ai(1, 0).max(0) as usize;
                self.val_int = s.chars().nth(idx).map(|c| c as i32).unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetFontColorR => {
                let idx = ai(0, 0).max(0) as usize;
                self.val_int = self.db.font_colors.get(idx).map(|c| c.r as i32).unwrap_or(255);
                self.val_is_str = false;
            }
            FuncId::GetFontColorG => {
                let idx = ai(0, 0).max(0) as usize;
                self.val_int = self.db.font_colors.get(idx).map(|c| c.g as i32).unwrap_or(255);
                self.val_is_str = false;
            }
            FuncId::GetFontColorB => {
                let idx = ai(0, 0).max(0) as usize;
                self.val_int = self.db.font_colors.get(idx).map(|c| c.b as i32).unwrap_or(255);
                self.val_is_str = false;
            }

            // Mouse & Input
            FuncId::ShowCursor => self.cursor_visible = true,
            FuncId::HideCursor => self.cursor_visible = false,
            FuncId::SetFixCursorType => self.fix_cursor_type = ai(0, -999),
            FuncId::EnableInput => {
                self.input_enabled = true;
                self.input_skip_bank = -1;
            }
            FuncId::DisableInput => {
                self.input_enabled = false;
                let skip_bank = ai(0, -1);
                let click_skip = ai(1, 1);
                self.input_skip_bank = if click_skip != 0 { skip_bank } else { -1 };
            }
            FuncId::GetMouseMoveFlg => {
                self.val_int = i32::from(self.mouse_moved);
                self.mouse_moved = false;
                self.val_is_str = false;
            }
            FuncId::SetMousePos => {
                let nx = ai(0, NOCHANGEVALUE);
                let ny = ai(1, NOCHANGEVALUE);
                let rel_x = args.first().is_some_and(|v| v.is_relative);
                let rel_y = args.get(1).is_some_and(|v| v.is_relative);
                if nx != NOCHANGEVALUE {
                    self.mouse_x = if rel_x { self.mouse_x + nx as f32 } else { nx as f32 };
                }
                if ny != NOCHANGEVALUE {
                    self.mouse_y = if rel_y { self.mouse_y + ny as f32 } else { ny as f32 };
                }
            }
            FuncId::GetMouseX => {
                self.val_int = self.mouse_x.round() as i32;
                self.val_is_str = false;
            }
            FuncId::GetMouseY => {
                self.val_int = self.mouse_y.round() as i32;
                self.val_is_str = false;
            }
            FuncId::IsClick => {
                self.val_int = i32::from(self.mouse_left_clicked);
                self.val_is_str = false;
            }

            // Script Control & Events
            FuncId::LoadScript => {
                let sname = astr(0);
                let bank = ai(1, 0);
                let bargs: Vec<i32> = args.iter().skip(2).map(|v| v.int_val).collect();
                self.load_script(&sname, bank, &bargs);
            }
            FuncId::LoadEvent => {
                let ev_no = ai(0, 0);
                let bargs: Vec<i32> = args.iter().skip(1).map(|v| v.int_val).collect();
                if let Some(ev) = self.db.events.get(ev_no as usize).cloned() {
                    self.event_no = ev_no;
                    self.persistent.event_flags.insert(ev_no, 1);
                    self.load_script(&ev.script_file, ev.bank_no, &bargs);
                }
            }
            FuncId::ChangeBank => {
                let bank = ai(0, 0);
                let bargs: Vec<i32> = args.iter().skip(1).map(|v| v.int_val).collect();
                if let Some(sc) = self.scripts.get(&to_lower_ascii(&self.cur_script_name)).cloned()
                {
                    self.cur_user_func = None;
                    self.jump_to_bank(&sc.main, bank, &bargs);
                }
            }
            FuncId::CallScript => {
                let sname = astr(0);
                let bank = ai(1, 0);
                let bargs: Vec<i32> = args.iter().skip(2).map(|v| v.int_val).collect();
                if let Some(sc) = self.resolve_script(&sname) {
                    self.call_stack.push(CallFrame {
                        script_name: self.cur_script_name.clone(),
                        user_func_id: self.cur_user_func,
                        int_vars: std::mem::take(&mut self.cur_ints),
                        str_vars: std::mem::take(&mut self.cur_strs),
                        pc: self.pc,
                        bank_no: self.cur_bank,
                        restore_vars: true,
                    });
                    self.cur_script_name = sc.name.clone();
                    self.cur_user_func = None;
                    self.cur_ints = vec![0; sc.main.int_var_names.len().max(16)];
                    self.cur_strs = vec![String::new(); sc.main.str_var_names.len().max(16)];
                    if !sc.main.init_code.is_empty() {
                        let mut iv = std::mem::take(&mut self.cur_ints);
                        let mut sv = std::mem::take(&mut self.cur_strs);
                        self.run_init_code(&sc.main, &mut iv, &mut sv);
                        self.cur_ints = iv;
                        self.cur_strs = sv;
                    }
                    self.jump_to_bank(&sc.main, bank, &bargs);
                }
            }
            FuncId::CallBank => {
                let bank = ai(0, 0);
                let bargs: Vec<i32> = args.iter().skip(1).map(|v| v.int_val).collect();
                if let Some(sc) = self.scripts.get(&to_lower_ascii(&self.cur_script_name)).cloned()
                {
                    // In NeXAS, CallBank executes a bank inside the same script file and shares
                    // cur_ints/cur_strs across banks (e.g. CorrectTouchCount in touch mini-games).
                    self.call_stack.push(CallFrame {
                        script_name: self.cur_script_name.clone(),
                        user_func_id: self.cur_user_func,
                        int_vars: Vec::new(),
                        str_vars: Vec::new(),
                        pc: self.pc,
                        bank_no: self.cur_bank,
                        restore_vars: false,
                    });
                    self.cur_user_func = None;
                    self.jump_to_bank(&sc.main, bank, &bargs);
                }
            }
            FuncId::Return => {
                self.return_from_frame(false);
            }
            FuncId::SetEventNo => self.event_no = ai(0, -1),
            FuncId::GetEventNo => {
                self.val_int = self.event_no;
                self.val_is_str = false;
            }
            FuncId::GetEventAreaNo => {
                let ev = ai(0, 0) as usize;
                self.val_int = self.db.events.get(ev).map(|e| e.area_no).unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::GetEventCharNo => {
                let ev = ai(0, 0) as usize;
                let idx = ai(1, 0).clamp(0, 7) as usize;
                self.val_int = self.db.events.get(ev).map(|e| e.char_nos[idx]).unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::GetPlayListPos | FuncId::GetPlayListMax => {
                self.val_int = 0;
                self.val_is_str = false;
            }

            // Flags
            FuncId::SetFlg => {
                self.flags.insert(ai(0, 0), ai(1, 0));
            }
            FuncId::GetFlg => {
                self.val_int = *self.flags.get(&ai(0, 0)).unwrap_or(&0);
                self.val_is_str = false;
            }
            FuncId::SetSystemFlg => {
                self.persistent.system_flags.insert(ai(0, 0), ai(1, 0));
                if ai(2, 1) != 0 {
                    self.saves.save_global(&self.persistent);
                }
            }
            FuncId::GetSystemFlg => {
                self.val_int = *self.persistent.system_flags.get(&ai(0, 0)).unwrap_or(&0);
                self.val_is_str = false;
            }
            FuncId::SetCGFlg => {
                self.persistent.cg_flags.insert(ai(0, 0), ai(1, 1));
            }
            FuncId::GetCGFlg => {
                self.val_int = *self.persistent.cg_flags.get(&ai(0, 0)).unwrap_or(&0);
                self.val_is_str = false;
            }
            FuncId::SetBGMFlg => {
                self.persistent.bgm_flags.insert(ai(0, 0), ai(1, 1));
            }
            FuncId::GetBGMFlg => {
                self.val_int = *self.persistent.bgm_flags.get(&ai(0, 0)).unwrap_or(&0);
                self.val_is_str = false;
            }
            FuncId::SetReplayFlg => {
                self.persistent.replay_flags.insert(ai(0, 0), ai(1, 1));
            }
            FuncId::GetReplayFlg => {
                self.val_int = *self.persistent.replay_flags.get(&ai(0, 0)).unwrap_or(&0);
                self.val_is_str = false;
            }
            FuncId::SetEventFlg => {
                self.persistent.event_flags.insert(ai(0, 0), ai(1, 1));
            }
            FuncId::GetEventFlg => {
                self.val_int = *self.persistent.event_flags.get(&ai(0, 0)).unwrap_or(&0);
                self.val_is_str = false;
            }
            FuncId::SetVoiceCharFlg => {
                self.persistent.voice_char_flags.insert(ai(0, 0), ai(1, 1));
            }
            FuncId::GetVoiceCharFlg => {
                self.val_int = *self.persistent.voice_char_flags.get(&ai(0, 0)).unwrap_or(&1);
                self.val_is_str = false;
            }

            // Choices & SelectButton
            FuncId::SetSelectMenu => {
                let choice_id = ai(0, 0);
                let text = clean_inline_with_names(
                    &astr(1),
                    &self.player_names,
                    &self.player_name_changed,
                );
                let disabled = ai(2, 0) != 0;
                self.choices.push(ChoiceItem {
                    id: choice_id,
                    text,
                    disabled,
                });
            }
            FuncId::SelectMenu => {
                self.auto_mode = false;
                self.skip_mode = false;
                self.waiting_choice = true;
                self.last_choice_rects.clear();
                self.hovered_choice = -1;
            }
            FuncId::SelectButton => {
                self.auto_mode = false;
                self.skip_mode = false;
                if self.faded_out_black && !self.transition.is_active() {
                    self.faded_out_black = false;
                }
                let name = astr(0);
                let cb_bank = ai(1, -1);
                let _def_btn = ai(2, 0);
                let can_cancel = ai(3, 0) != 0;
                let limit_ticks = ai(5, 0);
                let (limit_ms, _) = decode_nexas_time(limit_ticks);
                self.select_btn = SelectButtonState {
                    active: true,
                    name,
                    callback_bank: cb_bank,
                    can_cancel,
                    hovered_obj: -1,
                    time_limit_ms: limit_ms,
                    elapsed_ms: 0.0,
                };
                // Immediately check if mouse is already hovering a button
                let hit = self.hit_test_button_object(self.mouse_x, self.mouse_y, metrics);
                if hit >= 0 {
                    self.select_btn.hovered_obj = hit;
                    self.dispatch_select_button_event(SELECTBUTTON_SETFOCUS, hit, metrics);
                }
            }
            FuncId::ExitSelectButton => {
                self.cb_exited_select = true;
                self.cb_return_val = ai(0, -1);
            }

            // Window & Message
            FuncId::SetWindow => {
                self.message.window_open = true;
                self.message.windowless_active = false;
                self.message.window_hidden_by_user = false;
                self.message.window_type = ai(0, 0);
                self.message.window_pattern = ai(1, 0).clamp(0, 3);
                self.message.custom_pos = None;
            }
            FuncId::DelWindow => {
                self.message.window_open = false;
                self.message.windowless_active = false;
                self.message.waiting_click = false;
                self.message.custom_pos = None;
                self.control_bar_visible = false;
                self.save_bar_visible = false;
            }
            FuncId::ShowWindow => {
                self.message.window_open = true;
                self.message.windowless_active = false;
                self.message.window_hidden_by_user = false;
            }
            FuncId::HideWindow => {
                self.message.window_open = false;
                self.message.windowless_active = false;
                self.control_bar_visible = false;
                self.save_bar_visible = false;
            }
            FuncId::SetWindowFadeSpeed => {}
            FuncId::GetWindowFadeSpeed => {
                self.val_int = 10;
                self.val_is_str = false;
            }
            FuncId::SetCheckWindow => {
                let anim = ai(0, 0);
                self.overlay = OverlayState::CheckWindow {
                    anim_idx: anim,
                    prompt: "Confirm?".into(),
                    action: CheckWindowAction::ScriptCheck(anim),
                };
            }
            FuncId::SetMessage | FuncId::SetEndMessage | FuncId::SetMessageBackLogFace => {
                let (char_no, stand_no, speaker, raw_msg) = if id == FuncId::SetMessageBackLogFace {
                    (ai(0, -1), ai(1, -1), astr(3), astr(4))
                } else {
                    (ai(0, -1), ai(1, -1), astr(2), astr(3))
                };
                self.set_message(char_no, stand_no, speaker, raw_msg, id == FuncId::SetEndMessage);
            }
            FuncId::AddMessage => {
                let more = astr(0);
                self.append_message(more);
            }
            FuncId::DelMessage => {
                self.message.raw_speaker.clear();
                self.message.raw_message.clear();
                self.message.parsed = Default::default();
                self.message.revealed_chars = 0.0;
                self.message.waiting_click = false;
            }
            FuncId::WaitMessage => {
                // Explicit WaitMessage() ALWAYS waits for user click even after trailing `@k`!
                self.message.waiting_click = true;
                self.auto_timer_ms = 0.0;
            }
            FuncId::MessagePos => {
                let x = ai(0, 0);
                let y = ai(1, 0);
                let w = ai(2, self.db.ui.msg_text_width.max(600));
                if x < 0 && y < 0 {
                    self.message.custom_pos = None;
                } else {
                    self.message.custom_pos = Some((x as f32, y as f32, w.max(200) as f32));
                }
            }
            FuncId::MessageBox => {
                self.overlay = OverlayState::MessageBox {
                    text: clean_inline_with_names(
                        &astr(0),
                        &self.player_names,
                        &self.player_name_changed,
                    ),
                };
            }
            FuncId::SetInfoMessage => {
                let msg = clean_inline_with_names(
                    &astr(0),
                    &self.player_names,
                    &self.player_name_changed,
                );
                let kind = match ai(1, 0) {
                    1 => InfoMsgKind::Special,
                    2 => InfoMsgKind::Error,
                    _ => InfoMsgKind::Normal,
                };
                self.show_info_message(msg, kind);
            }
            FuncId::CancelAutoMode => self.auto_mode = false,
            FuncId::CancelSkipMode => self.skip_mode = false,
            FuncId::CancelNextJump => {}
            FuncId::IsSkip => {
                self.val_int = i32::from(self.skip_mode || self.ctrl_held);
                self.val_is_str = false;
            }
            FuncId::IsNextJump | FuncId::IsQuickJump => {
                self.val_int = 0;
                self.val_is_str = false;
            }
            FuncId::CreateMessageString => {
                self.val_str = clean_inline_with_names(
                    &astr(0),
                    &self.player_names,
                    &self.player_name_changed,
                );
                self.val_is_str = true;
            }

            // Visual CG
            FuncId::SetVisual => {
                let vis_no = ai(0, -1);
                let filter = ai(1, FILTER_NORMAL);
                let (r, g, b) = (ai(2, 100), ai(3, 100), ai(4, 100));
                let default_cx = self.db.screen_width as f32 * 0.5;
                let default_cy = self.db.screen_height as f32 * 0.5;
                // Loading a new base-plane visual resets active camera zoom and rotation.
                // Keep `faded_out_black` intact so `FadeOut -> SetVisual -> FadeIn` stays dark until the next transition.
                if self.cur_plane == 0 {
                    self.effects.zoom_x = Tween::constant(100.0);
                    self.effects.zoom_y = Tween::constant(100.0);
                    self.effects.zoom_cx = Tween::constant(default_cx);
                    self.effects.zoom_cy = Tween::constant(default_cy);
                    self.effects.rotate = Tween::constant(0.0);
                    self.effects.pinboke = Tween::constant(0.0);
                }
                let was_black = self.faded_out_black || self.effects.fade_level.value() <= 1.0;
                let pl = self.planes.entry(self.cur_plane).or_default();
                pl.visible = true;
                pl.visual_no = vis_no;
                pl.filter = filter;
                pl.filter_r = r;
                pl.filter_g = g;
                pl.filter_b = b;
                // Preserve `plane_x` / `plane_y` set by MovePlane (e.g. AddPlanePattern calls MovePlane before SetVisual).
                pl.scroll_x = Tween::constant(0.0);
                pl.scroll_y = Tween::constant(0.0);
                pl.fade_param = Tween::constant(100.0);
                pl.fade_type = FADE_ALPHA;
                if vis_no >= 0 {
                    pl.captured_screen = false;
                    pl.captured_black = false;
                    pl.need_capture_screen = false;
                    self.persistent.cg_flags.insert(vis_no, 1);
                    if let Some(v) = self.db.visuals.get(vis_no as usize) {
                        pl.base_file = v.base_file.clone();
                        pl.parts_file = v.parts_file.clone();
                        pl.parts_x = v.parts_x;
                        pl.parts_y = v.parts_y;
                        pl.visual_r = v.r;
                        pl.visual_g = v.g;
                        pl.visual_b = v.b;
                        pl.move_rate_x = if v.move_rate_x > 0 { v.move_rate_x } else { 100 };
                        pl.move_rate_y = if v.move_rate_y > 0 { v.move_rate_y } else { 100 };
                        pl.visual_scroll_x = -v.scroll_x as f32;
                        pl.visual_scroll_y = -v.scroll_y as f32;
                        pl.move_x = Tween::constant(0.0);
                        pl.move_y = Tween::constant(0.0);
                        let z = if v.zoom > 0 { v.zoom as f32 } else { 100.0 };
                        pl.zoom_x = Tween::constant(z);
                        pl.zoom_y = Tween::constant(z);
                        pl.zoom_cx = if v.width > 0 { v.width as f32 * 0.5 } else { default_cx };
                        pl.zoom_cy = if v.height > 0 { v.height as f32 * 0.5 } else { default_cy };
                    }
                } else {
                    // Script/method.src:71 & Ai Kiss / Aonatsu / Seifuku UF[105]/UF[126]:
                    // `SetVisual(-1)` captures the current composited screen onto this plane.
                    pl.base_file.clear();
                    pl.parts_file.clear();
                    pl.captured_screen = true;
                    pl.captured_black = was_black;
                    pl.need_capture_screen = !was_black;
                    pl.move_rate_x = 0;
                    pl.move_rate_y = 0;
                    pl.visual_scroll_x = 0.0;
                    pl.visual_scroll_y = 0.0;
                    pl.move_x = Tween::constant(0.0);
                    pl.move_y = Tween::constant(0.0);
                    pl.zoom_x = Tween::constant(100.0);
                    pl.zoom_y = Tween::constant(100.0);
                }
            }
            FuncId::DelVisual => {
                let pl = self.planes.entry(self.cur_plane).or_default();
                pl.visual_no = -1;
                pl.base_file.clear();
                pl.parts_file.clear();
                pl.visual_scroll_x = 0.0;
                pl.visual_scroll_y = 0.0;
                pl.captured_screen = false;
                pl.captured_black = false;
                pl.need_capture_screen = false;
            }
            FuncId::MoveVisual => {
                let (t, x, y, wait) = (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0));
                let pl = self.planes.entry(self.cur_plane).or_default();
                if x != NOCHANGEVALUE {
                    let tx = rel_val(&pl.move_x, 1, x, 0);
                    pl.move_x.start_to(tx, t);
                }
                if y != NOCHANGEVALUE {
                    let ty = rel_val(&pl.move_y, 2, y, 0);
                    pl.move_y.start_to(ty, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_visual_fx = true;
                }
            }
            FuncId::ZoomVisual | FuncId::ZoomExVisual => {
                let (t, zx, zy, cx, cy, wait) = (
                    ai(0, 0),
                    ai(1, 100),
                    ai(2, 100),
                    ai(3, self.db.screen_width / 2),
                    ai(4, self.db.screen_height / 2),
                    ai(5, 0),
                );
                let pl = self.planes.entry(self.cur_plane).or_default();
                if cx != NOCHANGEVALUE {
                    pl.zoom_cx = if is_rel(3) { pl.zoom_cx + cx as f32 } else { cx as f32 };
                }
                if cy != NOCHANGEVALUE {
                    pl.zoom_cy = if is_rel(4) { pl.zoom_cy + cy as f32 } else { cy as f32 };
                }
                if zx != NOCHANGEVALUE {
                    let tzx = rel_val(&pl.zoom_x, 1, zx, 0);
                    pl.zoom_x.start_to(tzx, t);
                }
                if zy != NOCHANGEVALUE {
                    let tzy = rel_val(&pl.zoom_y, 2, zy, 0);
                    pl.zoom_y.start_to(tzy, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_visual_fx = true;
                }
            }
            FuncId::FadeVisual | FuncId::FlashVisual | FuncId::FadeExVisual => {
                let (t, ftype, param, wait) = if id == FuncId::FadeExVisual {
                    (ai(0, 50), ai(1, FADE_ALPHA), ai(2, 100), ai(3, 0))
                } else {
                    (ai(0, 50), FADE_ALPHA, ai(1, 100), ai(2, 0))
                };
                let pl = self.planes.entry(self.cur_plane).or_default();
                if ftype != NOCHANGEVALUE {
                    pl.fade_type = ftype;
                }
                if param != NOCHANGEVALUE {
                    pl.fade_param.start_to(param as f32, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_visual_fx = true;
                }
            }
            FuncId::ChangeFilterVisual => {
                let pl = self.planes.entry(self.cur_plane).or_default();
                pl.filter = ai(0, FILTER_NORMAL);
                pl.filter_r = ai(1, 100);
                pl.filter_g = ai(2, 100);
                pl.filter_b = ai(3, 100);
            }
            FuncId::PinbokeVisual => {
                self.effects.pinboke.start_to(ai(1, 0).clamp(0, 100) as f32, ai(0, 0));
            }
            FuncId::MosaicVisual => {
                self.effects.mosaic.start_to(ai(1, 0).clamp(0, 128) as f32, ai(0, 0));
            }
            FuncId::WaitVisual | FuncId::WaitMoveVisual | FuncId::WaitZoomVisual
            | FuncId::WaitFadeVisual | FuncId::WaitFlashVisual | FuncId::WaitFadeExVisual => {
                let active = self.planes.values().any(|p| {
                    p.move_x.is_active()
                        || p.move_y.is_active()
                        || p.plane_x.is_active()
                        || p.plane_y.is_active()
                        || p.zoom_x.is_active()
                        || p.zoom_y.is_active()
                        || p.fade_param.is_active()
                });
                if active && !self.fast_forward_waits {
                    self.wait_visual_fx = true;
                }
            }
            FuncId::WaitMosaicVisual => {}
            FuncId::GetVisualNo => {
                self.val_int = self
                    .planes
                    .get(&self.cur_plane)
                    .map(|p| p.visual_no)
                    .unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::GetVisualWidth => {
                let f = self
                    .planes
                    .get(&self.cur_plane)
                    .map(|p| p.base_file.clone())
                    .unwrap_or_default();
                let (w, _) = if !f.is_empty() {
                    metrics.image_size(&f)
                } else {
                    (self.db.screen_width, self.db.screen_height)
                };
                self.val_int = w;
                self.val_is_str = false;
            }
            FuncId::GetVisualHeight => {
                let f = self
                    .planes
                    .get(&self.cur_plane)
                    .map(|p| p.base_file.clone())
                    .unwrap_or_default();
                let (_, h) = if !f.is_empty() {
                    metrics.image_size(&f)
                } else {
                    (self.db.screen_width, self.db.screen_height)
                };
                self.val_int = h;
                self.val_is_str = false;
            }

            // Transitions (Script/protdef.h parameter indices and units)
            FuncId::FadeIn => {
                self.start_transition(TransitionKind::FadeIn, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::FadeOut | FuncId::FadeOutAll => {
                self.start_transition(TransitionKind::FadeOut, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::FlashIn => {
                self.start_transition(TransitionKind::FlashIn, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::FlashOut => {
                self.start_transition(TransitionKind::FlashOut, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::AddIn => {
                self.start_transition(TransitionKind::AddIn, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::AddOut => {
                self.start_transition(TransitionKind::AddOut, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::CrossFade => {
                self.start_transition(TransitionKind::CrossFade, ai(0, 50), 0, ai(1, 0), true);
            }
            FuncId::TurnFadeIn | FuncId::TurnFadeOut | FuncId::TurnFlashIn | FuncId::TurnFlashOut => {
                let kind = match id {
                    FuncId::TurnFadeIn => TransitionKind::TurnFadeIn,
                    FuncId::TurnFadeOut => TransitionKind::TurnFadeOut,
                    FuncId::TurnFlashIn => TransitionKind::TurnFlashIn,
                    _ => TransitionKind::TurnFlashOut,
                };
                let tr = ScreenTransition {
                    kind,
                    dir_in: ai(1, 0),
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(2, 0));
            }
            FuncId::ZoomFadeIn
            | FuncId::ZoomFadeOut
            | FuncId::ZoomFlashIn
            | FuncId::ZoomFlashOut
            | FuncId::ZoomAddIn
            | FuncId::ZoomAddOut => {
                // protdef.h:1541-1591: (time, zx=100, zy=100, cx=W/2, cy=H/2, no_wait=0)
                let kind = match id {
                    FuncId::ZoomFadeIn => TransitionKind::ZoomFadeIn,
                    FuncId::ZoomFadeOut => TransitionKind::ZoomFadeOut,
                    FuncId::ZoomFlashIn => TransitionKind::ZoomFlashIn,
                    FuncId::ZoomFlashOut => TransitionKind::ZoomFlashOut,
                    FuncId::ZoomAddIn => TransitionKind::ZoomAddIn,
                    _ => TransitionKind::ZoomAddOut,
                };
                let sw = self.db.screen_width.max(1) as f32;
                let sh = self.db.screen_height.max(1) as f32;
                let zx = (ai(1, 100) as f32 / 100.0).max(0.01);
                let zy = (ai(2, 100) as f32 / 100.0).max(0.01);
                let cx = ai(3, self.db.screen_width / 2) as f32 / sw;
                let cy = ai(4, self.db.screen_height / 2) as f32 / sh;
                let tr = ScreenTransition {
                    kind,
                    in_zx: zx,
                    in_zy: zy,
                    in_cx: cx,
                    in_cy: cy,
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(5, 0));
            }
            FuncId::ZoomCrossFade => {
                // protdef.h:1603: (time, in_zx, in_zy, in_cx, in_cy, out_zx, out_zy, out_cx, out_cy, no_wait=0)
                let sw = self.db.screen_width.max(1) as f32;
                let sh = self.db.screen_height.max(1) as f32;
                let tr = ScreenTransition {
                    kind: TransitionKind::ZoomCrossFade,
                    need_capture_prev: true,
                    in_zx: (ai(1, 100) as f32 / 100.0).max(0.01),
                    in_zy: (ai(2, 100) as f32 / 100.0).max(0.01),
                    in_cx: ai(3, self.db.screen_width / 2) as f32 / sw,
                    in_cy: ai(4, self.db.screen_height / 2) as f32 / sh,
                    out_zx: (ai(5, 100) as f32 / 100.0).max(0.01),
                    out_zy: (ai(6, 100) as f32 / 100.0).max(0.01),
                    out_cx: ai(7, self.db.screen_width / 2) as f32 / sw,
                    out_cy: ai(8, self.db.screen_height / 2) as f32 / sh,
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(9, 0));
            }
            FuncId::RotateFadeIn
            | FuncId::RotateFadeOut
            | FuncId::RotateFlashIn
            | FuncId::RotateFlashOut
            | FuncId::RotateAddIn
            | FuncId::RotateAddOut => {
                // protdef.h:1614-1669: (time, angle_1024=0, zx=100, zy=100, cx=W/2, cy=H/2, no_wait=0)
                let kind = match id {
                    FuncId::RotateFadeIn => TransitionKind::RotateFadeIn,
                    FuncId::RotateFadeOut => TransitionKind::RotateFadeOut,
                    FuncId::RotateFlashIn => TransitionKind::RotateFlashIn,
                    FuncId::RotateFlashOut => TransitionKind::RotateFlashOut,
                    FuncId::RotateAddIn => TransitionKind::RotateAddIn,
                    _ => TransitionKind::RotateAddOut,
                };
                let sw = self.db.screen_width.max(1) as f32;
                let sh = self.db.screen_height.max(1) as f32;
                let ang_rad = (ai(1, 0) as f32 / 1024.0) * std::f32::consts::TAU;
                let tr = ScreenTransition {
                    kind,
                    in_rot_rad: ang_rad,
                    in_zx: (ai(2, 100) as f32 / 100.0).max(0.01),
                    in_zy: (ai(3, 100) as f32 / 100.0).max(0.01),
                    in_cx: ai(4, self.db.screen_width / 2) as f32 / sw,
                    in_cy: ai(5, self.db.screen_height / 2) as f32 / sh,
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(6, 0));
            }
            FuncId::RotateCrossFade => {
                // protdef.h:1683: (time, in_ang, in_zx, in_zy, in_cx, in_cy, out_ang, out_zx, out_zy, out_cx, out_cy, no_wait=0)
                let sw = self.db.screen_width.max(1) as f32;
                let sh = self.db.screen_height.max(1) as f32;
                let tr = ScreenTransition {
                    kind: TransitionKind::RotateCrossFade,
                    need_capture_prev: true,
                    in_rot_rad: (ai(1, 0) as f32 / 1024.0) * std::f32::consts::TAU,
                    in_zx: (ai(2, 100) as f32 / 100.0).max(0.01),
                    in_zy: (ai(3, 100) as f32 / 100.0).max(0.01),
                    in_cx: ai(4, self.db.screen_width / 2) as f32 / sw,
                    in_cy: ai(5, self.db.screen_height / 2) as f32 / sh,
                    out_rot_rad: (ai(6, 0) as f32 / 1024.0) * std::f32::consts::TAU,
                    out_zx: (ai(7, 100) as f32 / 100.0).max(0.01),
                    out_zy: (ai(8, 100) as f32 / 100.0).max(0.01),
                    out_cx: ai(9, self.db.screen_width / 2) as f32 / sw,
                    out_cy: ai(10, self.db.screen_height / 2) as f32 / sh,
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(11, 0));
            }
            FuncId::MosaicFadeIn => {
                self.start_transition(TransitionKind::MosaicFadeIn, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::MosaicFadeOut => {
                self.start_transition(TransitionKind::MosaicFadeOut, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::MosaicFlashIn => {
                self.start_transition(TransitionKind::MosaicFlashIn, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::MosaicFlashOut => {
                self.start_transition(TransitionKind::MosaicFlashOut, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::MosaicAddIn => {
                self.start_transition(TransitionKind::MosaicAddIn, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::MosaicAddOut => {
                self.start_transition(TransitionKind::MosaicAddOut, ai(0, 50), 0, ai(1, 0), false);
            }
            FuncId::MosaicCrossFade => {
                self.start_transition(TransitionKind::MosaicCrossFade, ai(0, 50), 0, ai(1, 0), true);
            }
            FuncId::ScrollFadeIn
            | FuncId::ScrollFadeOut
            | FuncId::ScrollFlashIn
            | FuncId::ScrollFlashOut
            | FuncId::ScrollAddIn
            | FuncId::ScrollAddOut
            | FuncId::ScrollIn
            | FuncId::ScrollOut => {
                // protdef.h:1748-1821: (time, dir=SCROLL_STOP, no_wait=0)
                let kind = match id {
                    FuncId::ScrollFadeIn => TransitionKind::ScrollFadeIn,
                    FuncId::ScrollFadeOut => TransitionKind::ScrollFadeOut,
                    FuncId::ScrollFlashIn => TransitionKind::ScrollFlashIn,
                    FuncId::ScrollFlashOut => TransitionKind::ScrollFlashOut,
                    FuncId::ScrollAddIn => TransitionKind::ScrollAddIn,
                    FuncId::ScrollAddOut => TransitionKind::ScrollAddOut,
                    FuncId::ScrollIn => TransitionKind::ScrollIn,
                    _ => TransitionKind::ScrollOut,
                };
                let tr = ScreenTransition {
                    kind,
                    dir_in: ai(1, 0),
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(2, 0));
            }
            FuncId::ScrollCrossFade | FuncId::ScrollCross => {
                // protdef.h:1803/1831: (time, in_dir=SCROLL_STOP, out_dir=SCROLL_STOP, no_wait=0)
                let kind = if id == FuncId::ScrollCross {
                    TransitionKind::ScrollCross
                } else {
                    TransitionKind::ScrollCrossFade
                };
                let tr = ScreenTransition {
                    kind,
                    need_capture_prev: true,
                    dir_in: ai(1, 0),
                    dir_out: ai(2, 0),
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(3, 0));
            }
            FuncId::WaveFadeIn
            | FuncId::WaveFadeOut
            | FuncId::WaveFlashIn
            | FuncId::WaveFlashOut
            | FuncId::WaveCrossFade => {
                // protdef.h:1960-2000: (time, strength=5, fineness=5, no_wait=0)
                let kind = match id {
                    FuncId::WaveFadeIn => TransitionKind::WaveFadeIn,
                    FuncId::WaveFadeOut => TransitionKind::WaveFadeOut,
                    FuncId::WaveFlashIn => TransitionKind::WaveFlashIn,
                    FuncId::WaveFlashOut => TransitionKind::WaveFlashOut,
                    _ => TransitionKind::WaveCrossFade,
                };
                let tr = ScreenTransition {
                    kind,
                    need_capture_prev: id == FuncId::WaveCrossFade,
                    wave_strength: ai(1, 5).max(1) as f32,
                    wave_fineness: ai(2, 5).max(1) as f32,
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 50), ai(3, 0));
            }
            FuncId::CurtainFadeIn => {
                self.start_transition(TransitionKind::CurtainFadeIn, ai(0, 100), 0, ai(1, 0), false);
            }
            FuncId::CurtainFadeOut => {
                self.start_transition(TransitionKind::CurtainFadeOut, ai(0, 100), 0, ai(1, 0), false);
            }
            FuncId::SideCurtainFadeIn | FuncId::SideCurtainFadeOut => {
                // protdef.h:1858-1869: (time, side=0, no_wait=0)
                let kind = if id == FuncId::SideCurtainFadeIn {
                    TransitionKind::SideCurtainFadeIn
                } else {
                    TransitionKind::SideCurtainFadeOut
                };
                let tr = ScreenTransition {
                    kind,
                    dir_in: ai(1, 0),
                    ..ScreenTransition::default()
                };
                self.start_transition_full(tr, ai(0, 100), ai(2, 0));
            }
            FuncId::RuleFadeIn => {
                self.start_transition(TransitionKind::RuleFadeIn, ai(0, 50), ai(1, 0), ai(2, 0), false);
            }
            FuncId::RuleFadeOut => {
                self.start_transition(TransitionKind::RuleFadeOut, ai(0, 50), ai(1, 0), ai(2, 0), false);
            }
            FuncId::RuleFlashIn => {
                self.start_transition(TransitionKind::RuleFlashIn, ai(0, 50), ai(1, 0), ai(2, 0), false);
            }
            FuncId::RuleFlashOut => {
                self.start_transition(TransitionKind::RuleFlashOut, ai(0, 50), ai(1, 0), ai(2, 0), false);
            }
            FuncId::RuleCrossFade => {
                self.start_transition(TransitionKind::RuleCrossFade, ai(0, 50), ai(1, 0), ai(2, 0), true);
            }
            FuncId::WaitFade => {
                if self.transition.is_active() {
                    self.wait_transition = true;
                }
            }

            // Screen Post-FX
            FuncId::Fade => {
                let (t, lvl, wait) = (ai(0, 0), ai(1, 100).clamp(0, 100) as f32, ai(2, 0));
                self.effects.fade_r = 255;
                self.effects.fade_g = 255;
                self.effects.fade_b = 255;
                self.effects.fade_level.start_to(lvl, t);
                if wait != 0 && self.effects.fade_level.is_active() && !self.fast_forward_waits {
                    self.wait_screen_fx = true;
                }
            }
            FuncId::Flash => {
                let (t, lvl, wait) = (ai(0, 0), ai(1, 0).clamp(0, 100) as f32, ai(2, 0));
                self.effects.flash_r = 255;
                self.effects.flash_g = 255;
                self.effects.flash_b = 255;
                self.effects.flash_level.start_to(lvl, t);
                if wait != 0 && self.effects.flash_level.is_active() && !self.fast_forward_waits {
                    self.wait_screen_fx = true;
                }
            }
            FuncId::FadeRGB => {
                let (t, wait) = (ai(0, 0), ai(4, 0));
                let r = ai(1, 255).clamp(0, 255);
                let g = ai(2, 255).clamp(0, 255);
                let b = ai(3, 255).clamp(0, 255);
                let mx = r.max(g).max(b);
                if mx <= 0 {
                    self.effects.fade_r = 255;
                    self.effects.fade_g = 255;
                    self.effects.fade_b = 255;
                    self.effects.fade_level.start_to(0.0, t);
                } else {
                    self.effects.fade_r = ((r * 255) / mx).clamp(0, 255) as u8;
                    self.effects.fade_g = ((g * 255) / mx).clamp(0, 255) as u8;
                    self.effects.fade_b = ((b * 255) / mx).clamp(0, 255) as u8;
                    self.effects.fade_level.start_to((mx as f32 / 2.55).clamp(0.0, 100.0), t);
                }
                if wait != 0 && self.effects.fade_level.is_active() && !self.fast_forward_waits {
                    self.wait_screen_fx = true;
                }
            }
            FuncId::FlashRGB => {
                let (t, wait) = (ai(0, 0), ai(4, 0));
                let r = ai(1, 0).clamp(0, 255);
                let g = ai(2, 0).clamp(0, 255);
                let b = ai(3, 0).clamp(0, 255);
                let mx = r.max(g).max(b);
                if mx <= 0 {
                    self.effects.flash_r = 255;
                    self.effects.flash_g = 255;
                    self.effects.flash_b = 255;
                    self.effects.flash_level.start_to(0.0, t);
                } else {
                    self.effects.flash_r = ((r * 255) / mx).clamp(0, 255) as u8;
                    self.effects.flash_g = ((g * 255) / mx).clamp(0, 255) as u8;
                    self.effects.flash_b = ((b * 255) / mx).clamp(0, 255) as u8;
                    self.effects.flash_level.start_to((mx as f32 / 2.55).clamp(0.0, 100.0), t);
                }
                if wait != 0 && self.effects.flash_level.is_active() && !self.fast_forward_waits {
                    self.wait_screen_fx = true;
                }
            }
            FuncId::Sepia | FuncId::SepiaAlpha => {
                self.effects.sepia.start_to(ai(1, 100).clamp(0, 100) as f32, ai(0, 0));
            }
            FuncId::Mono => self.effects.mono = ai(0, 1) != 0,
            FuncId::Negative => self.effects.negative = ai(0, 1) != 0,
            FuncId::Shake => {
                // protdef.h:2101: Shake(time=NORMAL, type=SHAKE_RANDOM, amp=8, cycle=1, wait=0)
                let raw_t = ai(0, 50);
                self.effects.shake.start(raw_t, ai(1, 1), ai(2, 8), ai(3, 1));
                if ai(4, 0) != 0 && (raw_t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_shake = true;
                }
            }
            FuncId::Zoom => {
                let (t, zx, zy, cx, cy, wait) = (
                    ai(0, 0),
                    ai(1, 100),
                    ai(2, 100),
                    ai(3, self.db.screen_width / 2),
                    ai(4, self.db.screen_height / 2),
                    ai(5, 0),
                );
                if zx != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.zoom_x, 1, zx, 0);
                    self.effects.zoom_x.start_to(v, t);
                }
                if zy != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.zoom_y, 2, zy, 0);
                    self.effects.zoom_y.start_to(v, t);
                }
                if cx != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.zoom_cx, 3, cx, 0);
                    self.effects.zoom_cx.start_to(v, t);
                }
                if cy != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.zoom_cy, 4, cy, 0);
                    self.effects.zoom_cy.start_to(v, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_zoom = true;
                }
            }
            FuncId::View => {
                let (t, z, wait) = (ai(0, 0), ai(1, 100), ai(2, 0));
                if z != NOCHANGEVALUE {
                    let vx = rel_val(&self.effects.zoom_x, 1, z, 0);
                    let vy = rel_val(&self.effects.zoom_y, 1, z, 0);
                    self.effects.zoom_x.start_to(vx, t);
                    self.effects.zoom_y.start_to(vy, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_zoom = true;
                }
            }
            FuncId::ViewCenter => {
                let (t, cx, cy, wait) = (
                    ai(0, 0),
                    ai(1, self.db.screen_width / 2),
                    ai(2, self.db.screen_height / 2),
                    ai(3, 0),
                );
                if cx != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.zoom_cx, 1, cx, 0);
                    self.effects.zoom_cx.start_to(v, t);
                }
                if cy != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.zoom_cy, 2, cy, 0);
                    self.effects.zoom_cy.start_to(v, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_zoom = true;
                }
            }
            FuncId::Rotate => {
                let (t, deg, wait) = (ai(0, 0), ai(1, 0), ai(2, 0));
                if deg != NOCHANGEVALUE {
                    let v = rel_val(&self.effects.rotate, 1, deg, 0);
                    self.effects.rotate.start_to(v, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_rotate = true;
                }
            }
            FuncId::Scroll => {
                let (t, sx, sy, wait) = (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0));
                let pl = self.planes.entry(self.cur_plane).or_default();
                if sx != NOCHANGEVALUE {
                    let v = rel_val(&pl.scroll_x, 1, sx, 0);
                    pl.scroll_x.start_to(v, t);
                }
                if sy != NOCHANGEVALUE {
                    let v = rel_val(&pl.scroll_y, 2, sy, 0);
                    pl.scroll_y.start_to(v, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_scroll = true;
                }
            }
            FuncId::Mosaic => {
                self.effects.mosaic.start_to(ai(1, 0) as f32, ai(0, 0));
            }
            FuncId::BGColor => {
                self.effects.bg_r = ai(1, 0).clamp(0, 255) as u8;
                self.effects.bg_g = ai(2, 0).clamp(0, 255) as u8;
                self.effects.bg_b = ai(3, 0).clamp(0, 255) as u8;
            }
            FuncId::Pinboke | FuncId::Blur | FuncId::BlurScroll | FuncId::BlurZoom => {
                self.effects.pinboke.start_to(ai(1, 0).clamp(0, 100) as f32, ai(0, 0));
            }
            FuncId::ClearFilter => {
                let default_cx = self.db.screen_width as f32 * 0.5;
                let default_cy = self.db.screen_height as f32 * 0.5;
                self.effects.sepia = Tween::constant(0.0);
                self.effects.mono = false;
                self.effects.negative = false;
                self.effects.mosaic = Tween::constant(0.0);
                self.effects.pinboke = Tween::constant(0.0);
                self.effects.fade_r = 255;
                self.effects.fade_g = 255;
                self.effects.fade_b = 255;
                self.effects.flash_r = 255;
                self.effects.flash_g = 255;
                self.effects.flash_b = 255;
                self.effects.flash_level = Tween::constant(0.0);
                self.effects.zoom_x = Tween::constant(100.0);
                self.effects.zoom_y = Tween::constant(100.0);
                self.effects.zoom_cx = Tween::constant(default_cx);
                self.effects.zoom_cy = Tween::constant(default_cy);
                self.effects.rotate = Tween::constant(0.0);
            }
            FuncId::WaitShake => {
                if self.effects.shake.active {
                    self.wait_shake = true;
                }
            }
            FuncId::WaitScroll => {
                if self
                    .planes
                    .values()
                    .any(|p| p.scroll_x.is_active() || p.scroll_y.is_active())
                {
                    self.wait_scroll = true;
                }
            }
            FuncId::WaitView | FuncId::WaitZoom => {
                if self.effects.zoom_x.is_active()
                    || self.effects.zoom_y.is_active()
                    || self.effects.zoom_cx.is_active()
                    || self.effects.zoom_cy.is_active()
                {
                    self.wait_zoom = true;
                }
            }
            FuncId::WaitRotate => {
                if self.effects.rotate.is_active() {
                    self.wait_rotate = true;
                }
            }
            FuncId::GetScrollX => {
                // Return final target on cur_plane so relative moves (`GetScrollX() + 200`) stay exact.
                self.val_int = self
                    .planes
                    .get(&self.cur_plane)
                    .map(|p| p.scroll_x.final_target().round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetScrollY => {
                self.val_int = self
                    .planes
                    .get(&self.cur_plane)
                    .map(|p| p.scroll_y.final_target().round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::RasterX | FuncId::RasterY | FuncId::WaveX | FuncId::WaveY
            | FuncId::NoiseX | FuncId::NoiseY | FuncId::Turn
            | FuncId::SpeedLine | FuncId::RadialLine
            | FuncId::Clip | FuncId::WaitFilter | FuncId::WaitPinboke
            | FuncId::WaitMosaic => {}

            // Stands
            // protdef.h:2467: SetStand(pos, stand_no, move_dir, time, no_wait, filter, r, g, b)
            // protdef.h:2513: SetStandEx(stand_no, pos, filter, r, g, b) uses (stand_no, pos) order.
            FuncId::SetStand => {
                let slot = ai(0, self.db.default_stand_center_slot);
                let stand_no = ai(1, -1);
                self.spawn_stand(
                    slot,
                    stand_no,
                    None,
                    ai(2, 0),
                    ai(3, 20),
                    ai(4, 0),
                    ai(5, FILTER_NORMAL),
                    ai(6, 100),
                    ai(7, 100),
                    ai(8, 100),
                );
            }
            FuncId::SetStandEx => {
                let stand_no = ai(0, -1);
                let slot = ai(1, self.db.default_stand_center_slot);
                self.spawn_stand(
                    slot,
                    stand_no,
                    None,
                    0,
                    0,
                    1,
                    ai(2, FILTER_NORMAL),
                    ai(3, 100),
                    ai(4, 100),
                    ai(5, 100),
                );
            }
            // protdef.h:2483: SetStandPos(pos, stand_no, x, y, zoom, move_dir, time, no_wait, filter, r, g, b)
            // protdef.h:2526: SetStandPosEx(stand_no, pos, x, y, zoom, filter, r, g, b) uses (stand_no, pos) order.
            FuncId::SetStandPos => {
                let slot = ai(0, 0);
                let stand_no = ai(1, -1);
                let (px, py, zoom) = (ai(2, 0), ai(3, 0), ai(4, 100));
                self.spawn_stand(
                    slot,
                    stand_no,
                    Some((px as f32, py as f32, zoom as f32)),
                    ai(5, 0),
                    ai(6, 20),
                    ai(7, 0),
                    ai(8, FILTER_NORMAL),
                    ai(9, 100),
                    ai(10, 100),
                    ai(11, 100),
                );
            }
            FuncId::SetStandPosEx => {
                let stand_no = ai(0, -1);
                let slot = ai(1, 0);
                let (px, py, zoom) = (ai(2, 0), ai(3, 0), ai(4, 100));
                self.spawn_stand(
                    slot,
                    stand_no,
                    Some((px as f32, py as f32, zoom as f32)),
                    0,
                    0,
                    1,
                    ai(5, FILTER_NORMAL),
                    ai(6, 100),
                    ai(7, 100),
                    ai(8, 100),
                );
            }
            FuncId::DelStand | FuncId::DelStandEx => {
                let slot = ai(0, self.db.default_stand_center_slot);
                let cp = self.cur_plane;
                let (move_dir, time, no_wait) = if id == FuncId::DelStand {
                    (ai(1, 0), ai(2, 20), ai(3, 0))
                } else {
                    (0, 0, 1)
                };
                let (dur, _) = decode_nexas_time(time);
                if dur <= 0.0 || self.fast_forward_waits {
                    if slot < 0 {
                        self.stands.retain(|_, s| s.plane_id != cp);
                    } else {
                        self.stands.remove(&pk(cp, slot));
                    }
                } else {
                    let slide = (self.db.screen_width as f32 * 0.065).clamp(64.0, 140.0);
                    let targets: Vec<SceneKey> = if slot < 0 {
                        self.stands
                            .iter()
                            .filter(|(_, s)| s.plane_id == cp)
                            .map(|(&k, _)| k)
                            .collect()
                    } else {
                        vec![pk(cp, slot)]
                    };
                    for k in targets {
                        if let Some(st) = self.stands.get_mut(&k) {
                            st.fade_param.start_to(0.0, time);
                            st.delete_on_fade_end = true;
                            let (tx, ty) = match move_dir {
                                1 => (-slide, 0.0),     // MOVE_LEFT
                                2 => (slide, 0.0),      // MOVE_RIGHT
                                3 => (0.0, -slide),     // MOVE_UP
                                4 => (0.0, slide),      // MOVE_DOWN
                                5 => (-slide, -slide),  // MOVE_LEFTUP
                                6 => (slide, -slide),   // MOVE_RIGHTUP
                                7 => (-slide, slide),   // MOVE_LEFTDOWN
                                8 => (slide, slide),    // MOVE_RIGHTDOWN
                                _ => (0.0, 0.0),
                            };
                            if tx != 0.0 {
                                let cur_x = st.move_x.value();
                                st.move_x.start_to(cur_x + tx, time);
                            }
                            if ty != 0.0 {
                                let cur_y = st.move_y.value();
                                st.move_y.start_to(cur_y + ty, time);
                            }
                        }
                    }
                    if no_wait == 0 {
                        self.wait_stand_pos = slot;
                    }
                }
            }
            FuncId::ChangeStand => {
                let (s1, s2, time, no_wait) = (ai(0, 0), ai(1, 0), ai(2, 50), ai(3, 0));
                let cp = self.cur_plane;
                let p1 = self.db.get_stand_pos(s1);
                let p2 = self.db.get_stand_pos(s2);
                let add_y = self.db.stand_add_y as f32;
                let st1 = self.stands.remove(&pk(cp, s1));
                let st2 = self.stands.remove(&pk(cp, s2));
                if let Some(mut a) = st1 {
                    a.slot = s2;
                    a.base_x = p2.x as f32;
                    a.base_y = p2.y as f32 + add_y;
                    a.move_x = Tween::constant((p1.x - p2.x) as f32);
                    a.move_x.start_to(0.0, time);
                    if p1.y != p2.y {
                        a.move_y = Tween::constant((p1.y - p2.y) as f32);
                        a.move_y.start_to(0.0, time);
                    }
                    self.stands.insert(pk(cp, s2), a);
                }
                if let Some(mut b) = st2 {
                    b.slot = s1;
                    b.base_x = p1.x as f32;
                    b.base_y = p1.y as f32 + add_y;
                    b.move_x = Tween::constant((p2.x - p1.x) as f32);
                    b.move_x.start_to(0.0, time);
                    if p1.y != p2.y {
                        b.move_y = Tween::constant((p2.y - p1.y) as f32);
                        b.move_y.start_to(0.0, time);
                    }
                    self.stands.insert(pk(cp, s1), b);
                }
                if no_wait == 0 && (time & 0xFFFF) > 0 {
                    self.wait_stand_pos = -1;
                }
            }
            FuncId::MoveStand => {
                let (slot, time, x, y, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    if x != NOCHANGEVALUE {
                        let tx = rel_val(&st.move_x, 2, x, task);
                        if task != 0 { st.move_x.enqueue_to(tx, time); } else { st.move_x.start_to(tx, time); }
                    }
                    if y != NOCHANGEVALUE {
                        let ty = rel_val(&st.move_y, 3, y, task);
                        if task != 0 { st.move_y.enqueue_to(ty, time); } else { st.move_y.start_to(ty, time); }
                    }
                    if wait != 0 {
                        self.wait_stand_pos = slot;
                    }
                }
            }
            FuncId::MoveAddStand => {
                let (slot, time, x, y, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    if x != NOCHANGEVALUE {
                        let tx = rel_val(&st.add_x, 2, x, task);
                        if task != 0 { st.add_x.enqueue_to(tx, time); } else { st.add_x.start_to(tx, time); }
                    }
                    if y != NOCHANGEVALUE {
                        let ty = rel_val(&st.add_y, 3, y, task);
                        if task != 0 { st.add_y.enqueue_to(ty, time); } else { st.add_y.start_to(ty, time); }
                    }
                    if wait != 0 {
                        self.wait_stand_pos = slot;
                    }
                }
            }
            FuncId::ZoomStand | FuncId::ViewStand => {
                let slot = ai(0, 0);
                let time = ai(1, 0);
                let (zx, zy, zx_idx, zy_idx, task) = if id == FuncId::ViewStand {
                    (ai(2, 100), ai(2, 100), 2usize, 2usize, ai(3, 0))
                } else {
                    (ai(2, 100), ai(3, 100), 2usize, 3usize, ai(4, 0))
                };
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    if zx != NOCHANGEVALUE {
                        st.zoom_cycle_x.stop();
                        let tzx = rel_val(&st.zoom_x, zx_idx, zx, task);
                        if task != 0 { st.zoom_x.enqueue_to(tzx, time); } else { st.zoom_x.start_to(tzx, time); }
                    }
                    if zy != NOCHANGEVALUE {
                        st.zoom_cycle_y.stop();
                        let tzy = rel_val(&st.zoom_y, zy_idx, zy, task);
                        if task != 0 { st.zoom_y.enqueue_to(tzy, time); } else { st.zoom_y.start_to(tzy, time); }
                    }
                }
            }
            FuncId::ZoomCycleStand => {
                // protdef.h:2597: (pos, time, start_x, start_y, end_x, end_y, task=0)
                let (slot, time, sx0, sy0, sx1, sy1) =
                    (ai(0, 0), ai(1, 0), ai(2, 100), ai(3, 100), ai(4, 100), ai(5, 100));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.zoom_x = Tween::constant(sx0 as f32);
                    st.zoom_y = Tween::constant(sy0 as f32);
                    st.zoom_cycle_x.start(time, sx0 as f32, sx1 as f32);
                    st.zoom_cycle_y.start(time, sy0 as f32, sy1 as f32);
                }
            }
            FuncId::RotateStand => {
                let (slot, time, deg, task) = (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    if deg != NOCHANGEVALUE {
                        st.rot_cycle.stop();
                        st.rotate_speed = 0.0;
                        let td = rel_val(&st.rotate, 2, deg, task);
                        if task != 0 { st.rotate.enqueue_to(td, time); } else { st.rotate.start_to(td, time); }
                    }
                }
            }
            FuncId::RotateSpeedStand => {
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    st.rot_cycle.stop();
                    st.rotate_speed = ai(2, 0) as f32 * 0.6;
                }
            }
            FuncId::RotateCycleStand => {
                let (slot, time, start_deg, end_deg) = (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.rotate_speed = 0.0;
                    st.rot_cycle.start(time, start_deg as f32, end_deg as f32);
                }
            }
            FuncId::TurnStand => {
                let (slot, time, rx, ry, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    if rx != NOCHANGEVALUE {
                        let trx = rel_val(&st.turn_x, 2, rx, task);
                        if task != 0 { st.turn_x.enqueue_to(trx, time); } else { st.turn_x.start_to(trx, time); }
                    }
                    if ry != NOCHANGEVALUE {
                        let try_ = rel_val(&st.turn_y, 3, ry, task);
                        if task != 0 { st.turn_y.enqueue_to(try_, time); } else { st.turn_y.start_to(try_, time); }
                    }
                    if wait != 0 {
                        self.wait_stand_pos = slot;
                    }
                }
            }
            FuncId::RasterXStand | FuncId::WaveXStand => {
                let slot = ai(0, 0);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.raster_x.start(ai(1, 0), ai(2, 8), ai(3, 8), ai(4, 8));
                }
            }
            FuncId::RasterYStand | FuncId::WaveYStand => {
                let slot = ai(0, 0);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.raster_y.start(ai(1, 0), ai(2, 8), ai(3, 8), ai(4, 8));
                }
            }
            FuncId::ShakeStand => {
                let slot = ai(0, 0);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.shake.start(ai(1, 50), ai(2, 1), ai(3, 8), ai(4, 1));
                    if ai(6, 0) != 0 {
                        self.wait_stand_pos = slot;
                    }
                }
            }
            FuncId::FadeStand => {
                let slot = ai(0, 0);
                let task = ai(4, 0);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    let ft = ai(2, FADE_ALPHA);
                    let fp = ai(3, 100);
                    if ft != NOCHANGEVALUE {
                        st.fade_type = ft;
                    }
                    if fp != NOCHANGEVALUE {
                        let tfp = rel_val(&st.fade_param, 3, fp, task);
                        if task != 0 { st.fade_param.enqueue_to(tfp, ai(1, 50)); } else { st.fade_param.start_to(tfp, ai(1, 50)); }
                    }
                    if ai(5, 0) != 0 {
                        self.wait_stand_pos = slot;
                    }
                }
            }
            FuncId::ChangeFilterStand => {
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    st.filter = ai(1, FILTER_NORMAL);
                    st.filter_r = ai(2, 100);
                    st.filter_g = ai(3, 100);
                    st.filter_b = ai(4, 100);
                }
            }
            FuncId::BlinkStand => {
                let (slot, time, start_v, end_v) = (ai(0, 0), ai(1, 0), ai(2, 100), ai(3, 100));
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.blink.start(time, start_v as f32, end_v as f32);
                }
            }
            FuncId::TurnSpeedStand | FuncId::TurnCycleStand | FuncId::NoiseXStand
            | FuncId::NoiseYStand | FuncId::PinbokeStand | FuncId::AfterimageStand
            | FuncId::MosaicStand => {}
            FuncId::WaitStand | FuncId::WaitMoveStand | FuncId::WaitMoveAddStand
            | FuncId::WaitZoomStand | FuncId::WaitRotateStand | FuncId::WaitShakeStand
            | FuncId::WaitFadeStand => {
                let slot = ai(0, -1);
                if self.is_stand_animating(self.cur_plane, slot) {
                    self.wait_stand_pos = slot;
                }
            }
            FuncId::GetStandNo => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .filter(|s| !s.delete_on_fade_end)
                    .map(|s| s.stand_no)
                    .unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::GetStandCharNo => {
                // Script/protdef.h:3011: argument is stand_no (index into stand.dat), not slot.
                let stand_no = ai(0, -1);
                self.val_int = if stand_no >= 0 {
                    self.db
                        .stands
                        .get(stand_no as usize)
                        .map(|d| d.char_no)
                        .unwrap_or(-1)
                } else {
                    -1
                };
                self.val_is_str = false;
            }
            FuncId::GetStandX => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| (s.base_x + s.move_x.final_target() + s.add_x.final_target()).round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandY => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| (s.base_y + s.move_y.final_target() + s.add_y.final_target()).round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandPosX => {
                self.val_int = self.db.get_stand_pos(ai(0, 0)).x;
                self.val_is_str = false;
            }
            FuncId::GetStandPosY => {
                self.val_int = self.db.get_stand_pos(ai(0, 0)).y;
                self.val_is_str = false;
            }
            FuncId::GetStandActX => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| (s.base_x * 2.0 + s.move_x.value() + s.add_x.value()).round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandActY => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| (s.base_y * 2.0 + s.move_y.value() + s.add_y.value()).round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandMoveX => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| s.move_x.final_target().round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandMoveY => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| s.move_y.final_target().round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandWidth => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| metrics.spm_bounds(&s.spm_file, s.anim_no, s.pat_no).width())
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetStandHeight => {
                self.val_int = self
                    .stands
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|s| metrics.spm_bounds(&s.spm_file, s.anim_no, s.pat_no).height())
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::IsExistStand => {
                self.val_int = i32::from(
                    self.stands
                        .get(&pk(self.cur_plane, ai(0, 0)))
                        .is_some_and(|s| !s.delete_on_fade_end),
                );
                self.val_is_str = false;
            }

            // Face
            FuncId::ShowFace => self.face_visible = true,
            FuncId::HideFace => self.face_visible = false,
            FuncId::EnableFaceFilter | FuncId::DisableFaceFilter => {}

            // Objects (NeXAS rejects negative object IDs, e.g., when SearchEmptyObject returns -1)
            FuncId::SetObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let file = astr(1);
                    let (x, y, attr) = (ai(2, 0) as f32, ai(3, 0) as f32, ai(4, 0));
                    if (attr & OBJATTR_MASK) != 0 && self.cur_plane > 0 && self.faded_out_black {
                        self.faded_out_black = false;
                    }
                    let mut obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Image { file },
                        x,
                        y,
                        attr,
                    );
                    obj.filter = ai(5, FILTER_NORMAL);
                    obj.filter_r = ai(6, 100);
                    obj.filter_g = ai(7, 100);
                    obj.filter_b = ai(8, 100);
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetAnimeObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let spm = astr(1);
                    let anim_no = ai(2, 0);
                    let (x, y, attr) = (ai(3, 0) as f32, ai(4, 0) as f32, ai(5, 0));
                    let looping = (attr & OBJATTR_NOLOOPANIME) == 0;
                    let init_ms = if (attr & OBJATTR_RANDOMANIME) != 0 {
                        Self::next_rand_f32(&mut self.rng_state) * 1000.0
                    } else {
                        0.0
                    };
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Anime {
                            spm,
                            anim_no,
                            pat_override: -1,
                            elapsed_ms: init_ms,
                            looping,
                            paused: false,
                        },
                        x,
                        y,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetSpriteObject => {
                // protdef.h: SetSpriteObject(id, spm, anim_no, pat_no, x, y, attr)
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let spm = astr(1);
                    let anim_no = ai(2, 0);
                    let pat = ai(3, -1);
                    let (x, y, attr) = (ai(4, 0) as f32, ai(5, 0) as f32, ai(6, 0));
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Anime {
                            spm,
                            anim_no,
                            pat_override: pat,
                            elapsed_ms: 0.0,
                            looping: false,
                            paused: true,
                        },
                        x,
                        y,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetFontObject | FuncId::SetStringObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let font_spec = astr(1);
                    let text = clean_inline_with_names(
                        &astr(2),
                        &self.player_names,
                        &self.player_name_changed,
                    );
                    let (x, y) = (ai(3, 0) as f32, ai(4, 0) as f32);
                    let (r, g, b) = (
                        ai(5, 255).clamp(0, 255) as u8,
                        ai(6, 255).clamp(0, 255) as u8,
                        ai(7, 255).clamp(0, 255) as u8,
                    );
                    let attr = ai(8, 0);
                    let default_size = self.db.ui.get_message_font(3).height.clamp(20, 40);
                    let font_size = parse_fnt_size_px(&font_spec).unwrap_or(default_size);
                    let low_fnt = font_spec.to_ascii_lowercase();
                    let bold = low_fnt.contains("bold")
                        || low_fnt.ends_with("b.fnt")
                        || low_fnt.contains("w7")
                        || low_fnt.contains("w9");
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Text {
                            text,
                            font_size,
                            r,
                            g,
                            b,
                            bold,
                            outline: false,
                        },
                        x,
                        y,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetFillObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let (x1, y1, x2, y2) = (ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0));
                    let (r, g, b) = (
                        ai(5, 0).clamp(0, 255) as u8,
                        ai(6, 0).clamp(0, 255) as u8,
                        ai(7, 0).clamp(0, 255) as u8,
                    );
                    let attr = ai(8, 0);
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::FillRect {
                            width: (x2 - x1).abs().max(1),
                            height: (y2 - y1).abs().max(1),
                            r,
                            g,
                            b,
                        },
                        x1.min(x2) as f32,
                        y1.min(y2) as f32,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetVisualObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let vis_no = ai(1, -1);
                    let (x, y, attr) = (ai(2, 0) as f32, ai(3, 0) as f32, ai(4, 0));
                    // Multi-plane mask fade-out macros (Ai Kiss / Aonatsu / Seifuku UF[106]/UF[127])
                    // cover Plane 0 with Plane 100's captured frame + OBJATTR_MASK and fade alpha 100->0.
                    if (attr & OBJATTR_MASK) != 0 && self.cur_plane > 0 && self.faded_out_black {
                        self.faded_out_black = false;
                    }
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Visual { visual_no: vis_no },
                        x,
                        y,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetStandObject => {
                // protdef.h:3485: SetStandObject(id, pos, stand_no, x, y, attr, filter, r, g, b)
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let pos = ai(1, -1);
                    let stand_no = ai(2, -1);
                    let (mut x, mut y) = (ai(3, 0) as f32, ai(4, 0) as f32);
                    let attr = ai(5, 0);
                    if pos >= 0 && (pos as usize) < self.db.stand_positions.len() {
                        let sp = self.db.get_stand_pos(pos);
                        x += sp.x as f32;
                        y += (sp.y + self.db.stand_add_y) as f32;
                    }
                    let mut obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Stand { stand_no },
                        x,
                        y,
                        attr,
                    );
                    obj.filter = ai(6, FILTER_NORMAL);
                    obj.filter_r = ai(7, 100);
                    obj.filter_g = ai(8, 100);
                    obj.filter_b = ai(9, 100);
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetFaceObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let file = astr(2);
                    let (x, y, attr) = (ai(3, 0) as f32, ai(4, 0) as f32, ai(5, 0));
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Image { file },
                        x,
                        y,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetMovieObject => {
                let obj_id = ai(0, 0);
                if obj_id >= 0 {
                    let file = astr(1);
                    let x = ai(2, 0) as f32;
                    let y = ai(3, 0) as f32;
                    let attr = ai(4, 0);
                    let looping = (attr & OBJATTR_NOLOOPANIME) == 0;
                    if (attr & OBJATTR_BG_MOVIE) == 0 {
                        // Cancel active skip/auto and clear FadeOut blanking for foreground OP/ED movies
                        self.skip_mode = false;
                        self.auto_mode = false;
                        self.faded_out_black = false;
                    }
                    let vk = video_key(self.cur_plane, obj_id);
                    self.videos.stop(vk);
                    if let Some(loc) = self.vfs.locate_movie(&file) {
                        self.videos.play_object(
                            vk,
                            loc,
                            Arc::clone(&self.audio),
                            looping,
                            100,
                        );
                    } else {
                        log::warn!("SetMovieObject asset not found: {file}");
                    }
                    let obj = SceneObject::new(
                        obj_id,
                        self.cur_plane,
                        ObjectKind::Movie {
                            file,
                            volume: 100,
                            looping,
                            paused: false,
                        },
                        x,
                        y,
                        attr,
                    );
                    self.objects.insert(pk(self.cur_plane, obj_id), obj);
                }
            }
            FuncId::SetCharCodeObject
            | FuncId::SetCopyObject | FuncId::SetCopyStandObject | FuncId::SetCopyScreenObject => {}
            FuncId::DelObject => {
                let obj_id = ai(0, -1);
                let cp = self.cur_plane;
                if obj_id < 0 {
                    let vks: Vec<i32> = self
                        .objects
                        .values()
                        .filter(|o| o.plane_id == cp && matches!(o.kind, ObjectKind::Movie { .. }))
                        .map(|o| video_key(o.plane_id, o.id))
                        .collect();
                    for vk in vks {
                        self.videos.stop(vk);
                    }
                    self.objects.retain(|_, o| o.plane_id != cp);
                } else {
                    self.videos.stop(video_key(cp, obj_id));
                    self.objects.remove(&pk(cp, obj_id));
                }
            }
            FuncId::MoveObject => {
                let (obj_id, time, x, y, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if x != NOCHANGEVALUE {
                        let tx = rel_val(&o.x, 2, x, task);
                        if task != 0 { o.x.enqueue_to(tx, time); } else { o.x.start_to(tx, time); }
                    }
                    if y != NOCHANGEVALUE {
                        let ty = rel_val(&o.y, 3, y, task);
                        if task != 0 { o.y.enqueue_to(ty, time); } else { o.y.start_to(ty, time); }
                    }
                    if wait != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::MoveAddObject | FuncId::MoveAddExObject => {
                let (obj_id, time, x, y, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if x != NOCHANGEVALUE {
                        let tx = rel_val(&o.add_x, 2, x, task);
                        if task != 0 { o.add_x.enqueue_to(tx, time); } else { o.add_x.start_to(tx, time); }
                    }
                    if y != NOCHANGEVALUE {
                        let ty = rel_val(&o.add_y, 3, y, task);
                        if task != 0 { o.add_y.enqueue_to(ty, time); } else { o.add_y.start_to(ty, time); }
                    }
                    if wait != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::MoveSpeedObject => {
                let (obj_id, time, vx, vy, _task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.vel_x = vx as f32 / 100.0;
                    o.vel_y = vy as f32 / 100.0;
                    let (dur, _) = decode_nexas_time(time);
                    o.vel_timer_ms = if dur > 0.0 { Some(dur) } else { None };
                    if wait != 0 && dur > 0.0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::MoveVectorObject => {
                // protdef.h:3554: MoveVectorObject(id, time, speed(100=1px/frame), angle_deg, task, wait)
                let (obj_id, time, spd, deg, _task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    let ang = (deg as f32).to_radians();
                    let s = spd as f32 / 100.0;
                    o.vel_x = ang.cos() * s;
                    o.vel_y = ang.sin() * s;
                    let (dur, _) = decode_nexas_time(time);
                    o.vel_timer_ms = if dur > 0.0 { Some(dur) } else { None };
                    if wait != 0 && dur > 0.0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::ViewObject => {
                let (obj_id, time, z, task) = (ai(0, 0), ai(1, 0), ai(2, 100), ai(3, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if z != NOCHANGEVALUE {
                        o.zoom_cycle_x.stop();
                        o.zoom_cycle_y.stop();
                        let tzx = rel_val(&o.zoom_x, 2, z, task);
                        let tzy = rel_val(&o.zoom_y, 2, z, task);
                        if task != 0 {
                            o.zoom_x.enqueue_to(tzx, time);
                            o.zoom_y.enqueue_to(tzy, time);
                        } else {
                            o.zoom_x.start_to(tzx, time);
                            o.zoom_y.start_to(tzy, time);
                        }
                    }
                }
            }
            FuncId::ZoomObject => {
                let (obj_id, time, zx, zy, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 100), ai(3, 100), ai(4, 0), ai(5, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if zx != NOCHANGEVALUE {
                        o.zoom_cycle_x.stop();
                        let tzx = rel_val(&o.zoom_x, 2, zx, task);
                        if task != 0 { o.zoom_x.enqueue_to(tzx, time); } else { o.zoom_x.start_to(tzx, time); }
                    }
                    if zy != NOCHANGEVALUE {
                        o.zoom_cycle_y.stop();
                        let tzy = rel_val(&o.zoom_y, 3, zy, task);
                        if task != 0 { o.zoom_y.enqueue_to(tzy, time); } else { o.zoom_y.start_to(tzy, time); }
                    }
                    if wait != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::ZoomCycleObject => {
                // protdef.h:3633: (id, time, start_x, start_y, end_x, end_y, task=0)
                let (obj_id, time, sx0, sy0, sx1, sy1) =
                    (ai(0, 0), ai(1, 0), ai(2, 100), ai(3, 100), ai(4, 100), ai(5, 100));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.zoom_x = Tween::constant(sx0 as f32);
                    o.zoom_y = Tween::constant(sy0 as f32);
                    o.zoom_cycle_x.start(time, sx0 as f32, sx1 as f32);
                    o.zoom_cycle_y.start(time, sy0 as f32, sy1 as f32);
                }
            }
            FuncId::RotateObject => {
                let (obj_id, time, deg, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if deg != NOCHANGEVALUE {
                        o.rot_cycle.stop();
                        o.rotate_speed = 0.0;
                        let td = rel_val(&o.rotate, 2, deg, task);
                        if task != 0 { o.rotate.enqueue_to(td, time); } else { o.rotate.start_to(td, time); }
                    }
                    if wait != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::RotateSpeedObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.rot_cycle.stop();
                    // protdef.h:3655: 100 = 1 degree per 60fps frame (= 60 deg/sec)
                    o.rotate_speed = ai(2, 0) as f32 * 0.6;
                }
            }
            FuncId::RotateCycleObject => {
                let (obj_id, time, start_deg, end_deg) = (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.rotate_speed = 0.0;
                    o.rot_cycle.start(time, start_deg as f32, end_deg as f32);
                }
            }
            FuncId::TurnObject => {
                let (obj_id, time, rx, ry, task, wait) =
                    (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if rx != NOCHANGEVALUE {
                        let trx = rel_val(&o.turn_x, 2, rx, task);
                        if task != 0 { o.turn_x.enqueue_to(trx, time); } else { o.turn_x.start_to(trx, time); }
                    }
                    if ry != NOCHANGEVALUE {
                        let try_ = rel_val(&o.turn_y, 3, ry, task);
                        if task != 0 { o.turn_y.enqueue_to(try_, time); } else { o.turn_y.start_to(try_, time); }
                    }
                    if wait != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::RasterXObject | FuncId::WaveXObject => {
                let obj_id = ai(0, 0);
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.raster_x.start(ai(1, 0), ai(2, 8), ai(3, 8), ai(4, 8));
                }
            }
            FuncId::RasterYObject | FuncId::WaveYObject => {
                let obj_id = ai(0, 0);
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.raster_y.start(ai(1, 0), ai(2, 8), ai(3, 8), ai(4, 8));
                }
            }
            FuncId::ShakeObject => {
                let obj_id = ai(0, 0);
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.shake.start(ai(1, 50), ai(2, 1), ai(3, 8), ai(4, 1));
                    if ai(6, 0) != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::FadeObject => {
                let obj_id = ai(0, 0);
                let time = ai(1, 50);
                let ftype = ai(2, FADE_ALPHA);
                let fparam = ai(3, 100);
                let task = ai(4, 0);
                let wait = ai(5, 0);
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if ftype != NOCHANGEVALUE {
                        o.fade_type = ftype;
                    }
                    if fparam != NOCHANGEVALUE {
                        let tfp = rel_val(&o.fade_param, 3, fparam, task);
                        if task != 0 {
                            o.fade_param.enqueue_to(tfp, time);
                        } else {
                            o.fade_param.start_to(tfp, time);
                        }
                    }
                    if wait != 0 {
                        self.wait_obj_id = obj_id;
                    }
                }
            }
            FuncId::ClipObject => {
                // protdef.h: ClipObject(id, time, left, top, right, bottom, task, wait, rel)
                let obj_id = ai(0, 0);
                let (l, t, r, b) = (ai(2, 0), ai(3, 0), ai(4, 0), ai(5, 0));
                let rel = ai(8, 0) != 0;
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if l == 0 && t == 0 && r == 0 && b == 0 {
                        o.clip_rect = None;
                    } else {
                        o.clip_rect = Some([l as f32, t as f32, r as f32, b as f32]);
                        o.clip_relative = rel;
                    }
                }
            }
            FuncId::BlinkObject => {
                // protdef.h:3912: BlinkObject(id, time, start_val=100, end_val=100, task=0)
                let (obj_id, time, start_v, end_v) = (ai(0, 0), ai(1, 0), ai(2, 100), ai(3, 100));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.blink.start(time, start_v as f32, end_v as f32);
                }
            }
            FuncId::SEPlayObject => {
                // protdef.h:3924: SEPlayObject(id, delay_time, file, end_wait_time, task, wait)
                let fname = astr(2);
                if let Some(dec) = self.load_decoded_audio(&fname) {
                    if let Ok(mut a) = self.audio.lock() {
                        a.play_se_oneshot(dec, 100, 0, 100);
                    }
                }
            }
            FuncId::DeleteFilterObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.filter = FILTER_NORMAL;
                    o.filter_r = 100;
                    o.filter_g = 100;
                    o.filter_b = 100;
                }
            }
            FuncId::TurnSpeedObject | FuncId::TurnCycleObject | FuncId::NoiseXObject
            | FuncId::NoiseYObject | FuncId::PinbokeObject | FuncId::AfterimageObject
            | FuncId::FadeFilterObject | FuncId::ScreenBlendObject
            | FuncId::MosaicObject | FuncId::ScrollLinkObject | FuncId::BGMLinkObject
            | FuncId::RotateLinkObject | FuncId::ChangeBlureObject => {}
            FuncId::SetVolumeMovieObject => {
                let obj_id = ai(0, 0);
                let vol = ai(1, 100).clamp(0, 100);
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if let ObjectKind::Movie { volume, .. } = &mut o.kind {
                        *volume = vol;
                    }
                }
                self.videos.set_volume(video_key(self.cur_plane, obj_id), vol);
            }
            FuncId::MirrorObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.mirror_x = ai(1, 0) != 0;
                    o.mirror_y = ai(2, 0) != 0;
                }
            }
            FuncId::ChangeObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.kind = ObjectKind::Image { file: astr(2) };
                }
            }
            FuncId::ChangeVisualObjectNo => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.kind = ObjectKind::Visual {
                        visual_no: ai(2, -1),
                    };
                }
            }
            FuncId::ChangeStandObjectNo => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.kind = ObjectKind::Stand {
                        stand_no: ai(2, -1),
                    };
                }
            }
            FuncId::ChangeFilterObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.filter = ai(1, FILTER_NORMAL);
                    o.filter_r = ai(2, 100);
                    o.filter_g = ai(3, 100);
                    o.filter_b = ai(4, 100);
                }
            }
            FuncId::TileObject => {
                // protdef.h:4043: TileObject(id, horiz_tile_bool, vert_tile_bool)
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.tile_x = i32::from(ai(1, 0) != 0);
                    o.tile_y = i32::from(ai(2, 0) != 0);
                }
            }
            FuncId::HideObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.hidden = ai(1, 0) != 0;
                }
            }
            FuncId::ButtonObject => {
                let obj_id = ai(0, 0);
                let name = astr(1);
                let enable = ai(2, 1) != 0;
                let selectable = ai(3, 1) != 0;
                let pixel_hit = ai(4, 0) != 0;
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    o.is_button = enable;
                    o.button_selectable = selectable;
                    o.button_pixel_hit = pixel_hit;
                    o.button_name = name;
                }
            }
            FuncId::DisableSystemSEButtonObject => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.disable_se_mask = ai(1, 0) as u32;
                }
            }
            FuncId::IsEnableButton => {
                self.val_int = i32::from(
                    self.objects
                        .get(&pk(self.cur_plane, ai(0, 0)))
                        .is_some_and(|o| o.is_button && o.button_selectable),
                );
                self.val_is_str = false;
            }
            FuncId::SetAttributeObject => {
                let obj_id = ai(0, 0);
                let attr = ai(1, 0);
                let cp = self.cur_plane;
                if let Some(o) = self.objects.get_mut(&pk(cp, obj_id)) {
                    o.attr = attr;
                    if let ObjectKind::Movie { looping, .. } = &mut o.kind {
                        *looping = (attr & OBJATTR_NOLOOPANIME) == 0;
                        self.videos.set_looping(video_key(cp, obj_id), *looping);
                    }
                }
            }
            FuncId::SkipAnimeObject => {
                let obj_id = ai(0, 0);
                let cp = self.cur_plane;
                if let Some(o) = self.objects.get_mut(&pk(cp, obj_id)) {
                    match &mut o.kind {
                        ObjectKind::Anime { looping, .. } => *looping = false,
                        ObjectKind::Movie { looping, .. } => {
                            *looping = false;
                            self.videos.set_looping(video_key(cp, obj_id), false);
                        }
                        _ => {}
                    }
                }
            }
            FuncId::PauseAnimeObject => {
                let obj_id = ai(0, 0);
                let cp = self.cur_plane;
                if let Some(o) = self.objects.get_mut(&pk(cp, obj_id)) {
                    match &mut o.kind {
                        ObjectKind::Anime { paused, .. } => *paused = true,
                        ObjectKind::Movie { paused, .. } => {
                            *paused = true;
                            self.videos.set_paused(video_key(cp, obj_id), true);
                        }
                        _ => {}
                    }
                }
            }
            FuncId::ResumeAnimeObject => {
                let obj_id = ai(0, 0);
                let cp = self.cur_plane;
                if let Some(o) = self.objects.get_mut(&pk(cp, obj_id)) {
                    match &mut o.kind {
                        ObjectKind::Anime { paused, .. } => *paused = false,
                        ObjectKind::Movie { paused, .. } => {
                            *paused = false;
                            self.videos.set_paused(video_key(cp, obj_id), false);
                        }
                        _ => {}
                    }
                }
            }
            FuncId::WaitAnimeObject => {
                let obj_id = ai(0, -1);
                let cp = self.cur_plane;
                let is_nonloop_movie = if obj_id >= 0 {
                    self.objects
                        .get(&pk(cp, obj_id))
                        .is_some_and(|o| matches!(o.kind, ObjectKind::Movie { looping: false, .. }))
                } else {
                    self.objects
                        .values()
                        .any(|o| o.plane_id == cp && matches!(o.kind, ObjectKind::Movie { looping: false, .. }))
                };
                if is_nonloop_movie {
                    self.wait_movie_obj_id = if obj_id >= 0 { video_key(cp, obj_id) } else { -1 };
                    self.wait_movie_can_skip = false;
                } else if self.is_object_animating(cp, obj_id) {
                    self.wait_obj_id = obj_id;
                }
            }
            FuncId::WaitMovieObject => {
                let obj_id = ai(0, -1);
                let can_skip = ai(1, 0) != 0;
                let cp = self.cur_plane;
                // A movie waited via WaitMovieObject MUST finish at EOF rather than looping infinitely
                // even if SetMovieObject was called without OBJATTR_NOLOOPANIME (e.g. Seifuku/Nekura/AQUARIUM).
                let target_vk = if obj_id >= 0 {
                    let vk = video_key(cp, obj_id);
                    self.videos.set_looping(vk, false);
                    if let Some(o) = self.objects.get_mut(&pk(cp, obj_id)) {
                        if let ObjectKind::Movie { looping, .. } = &mut o.kind {
                            *looping = false;
                        }
                    }
                    vk
                } else {
                    for o in self.objects.values_mut() {
                        if (o.attr & OBJATTR_BG_MOVIE) == 0 {
                            if let ObjectKind::Movie { looping, .. } = &mut o.kind {
                                *looping = false;
                                self.videos.set_looping(video_key(o.plane_id, o.id), false);
                            }
                        }
                    }
                    -1
                };
                if target_vk < 0 || !self.videos.is_finished(target_vk) {
                    self.wait_movie_obj_id = target_vk;
                    self.wait_movie_can_skip = can_skip;
                }
            }
            FuncId::WaitObject
            | FuncId::WaitMoveObject
            | FuncId::WaitMoveAddObject
            | FuncId::WaitMoveSpeedObject
            | FuncId::WaitMoveVectorObject
            | FuncId::WaitViewObject
            | FuncId::WaitZoomObject
            | FuncId::WaitRotateObject
            | FuncId::WaitShakeObject
            | FuncId::WaitFadeObject => {
                let obj_id = ai(0, -1);
                let task = ai(1, 0);
                let cp = self.cur_plane;
                if task != 0 && obj_id >= 0 {
                    // Task-queue synchronization barrier (critical for FeelIcon_汗.spm fade-out delay.):
                    // Hold shorter channels (especially fade_param) until the waited channel finishes.
                    if let Some(o) = self.objects.get_mut(&pk(cp, obj_id)) {
                        let target_ms = match id {
                            FuncId::WaitMoveSpeedObject | FuncId::WaitMoveVectorObject => {
                                o.vel_timer_ms.unwrap_or(0.0).max(o.zoom_x.remaining_ms()).max(o.zoom_y.remaining_ms())
                            }
                            FuncId::WaitMoveObject => o.x.remaining_ms().max(o.y.remaining_ms()),
                            FuncId::WaitMoveAddObject => o.add_x.remaining_ms().max(o.add_y.remaining_ms()),
                            FuncId::WaitZoomObject | FuncId::WaitViewObject => {
                                o.zoom_x.remaining_ms().max(o.zoom_y.remaining_ms())
                            }
                            FuncId::WaitRotateObject => o.rotate.remaining_ms(),
                            FuncId::WaitFadeObject => o.fade_param.remaining_ms(),
                            _ => o
                                .x
                                .remaining_ms()
                                .max(o.y.remaining_ms())
                                .max(o.zoom_x.remaining_ms())
                                .max(o.vel_timer_ms.unwrap_or(0.0)),
                        };
                        let fade_rem = o.fade_param.remaining_ms();
                        if target_ms > fade_rem + 1.0 {
                            o.fade_param.enqueue_hold_ms(target_ms - fade_rem);
                        }
                    }
                } else if self.is_object_animating(cp, obj_id) {
                    self.wait_obj_id = obj_id;
                }
            }
            FuncId::StopObject => {
                self.finish_object_anims(self.cur_plane, ai(0, -1));
            }
            FuncId::SetObjectOrigin => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.origin_x = ai(1, 0) as f32;
                    o.origin_y = ai(2, 0) as f32;
                }
            }
            FuncId::SetObjectZoomCenter => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.zoom_cx = ai(1, 0) as f32;
                    o.zoom_cy = ai(2, 0) as f32;
                    o.has_custom_zoom_center = true;
                }
            }
            FuncId::SetObjectRotateCenter => {
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    o.rotate_cx = ai(1, 0) as f32;
                    o.rotate_cy = ai(2, 0) as f32;
                    o.has_custom_rotate_center = true;
                }
            }
            FuncId::SetObjectAnimeNo => {
                let (obj_id, ano, pno, change_type) = (ai(0, 0), ai(1, -1), ai(2, -1), ai(3, 0));
                if let Some(o) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if let ObjectKind::Anime {
                        anim_no,
                        pat_override,
                        elapsed_ms,
                        looping,
                        ..
                    } = &mut o.kind
                    {
                        if ano >= 0 {
                            *anim_no = ano;
                        }
                        if pno >= 0 {
                            *pat_override = pno;
                        } else if ano >= 0 {
                            *pat_override = -1;
                        }
                        if (change_type & 0xFFFF) == 1 {
                            *looping = false;
                        } else if (change_type & 0xFFFF) == 2 {
                            *looping = true;
                        }
                        if (change_type as u32 & 0x4000_0000) != 0 || ano >= 0 {
                            *elapsed_ms = 0.0;
                        }
                    }
                }
            }
            FuncId::GetObjectAnimeNo => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .and_then(|o| match o.kind {
                        ObjectKind::Anime { anim_no, .. } => Some(anim_no),
                        _ => None,
                    })
                    .unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::GetObjectAnimeMax => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .and_then(|o| match &o.kind {
                        ObjectKind::Anime { spm, .. } => Some(metrics.spm_anim_count(spm)),
                        _ => None,
                    })
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectX => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| o.x.final_target().round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectY => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| o.y.final_target().round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectActX => {
                self.val_int = self.objects.get(&pk(self.cur_plane, ai(0, 0))).map(|o| o.act_x().round() as i32).unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectActY => {
                self.val_int = self.objects.get(&pk(self.cur_plane, ai(0, 0))).map(|o| o.act_y().round() as i32).unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectOriginX => {
                self.val_int = self.objects.get(&pk(self.cur_plane, ai(0, 0))).map(|o| o.origin_x.round() as i32).unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectOriginY => {
                self.val_int = self.objects.get(&pk(self.cur_plane, ai(0, 0))).map(|o| o.origin_y.round() as i32).unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectWidth => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| self.object_screen_rect(o, metrics).2.round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectHeight => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| self.object_screen_rect(o, metrics).3.round() as i32)
                    .unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectZoomX => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| o.zoom_x.final_target().round() as i32)
                    .unwrap_or(100);
                self.val_is_str = false;
            }
            FuncId::GetObjectZoomY => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| o.zoom_y.final_target().round() as i32)
                    .unwrap_or(100);
                self.val_is_str = false;
            }
            FuncId::GetObjectFadeType => {
                self.val_int = self.objects.get(&pk(self.cur_plane, ai(0, 0))).map(|o| o.fade_type).unwrap_or(0);
                self.val_is_str = false;
            }
            FuncId::GetObjectFadeParam => {
                self.val_int = self
                    .objects
                    .get(&pk(self.cur_plane, ai(0, 0)))
                    .map(|o| o.fade_param.final_target().round() as i32)
                    .unwrap_or(100);
                self.val_is_str = false;
            }
            FuncId::IsExistObject => {
                self.val_int = i32::from(self.objects.contains_key(&pk(self.cur_plane, ai(0, 0))));
                self.val_is_str = false;
            }
            FuncId::SearchEmptyObject => {
                let (mut s, e, step) = (ai(0, 0), ai(1, 999), ai(2, 1).max(1));
                let cp = self.cur_plane;
                let mut found = -1;
                while s <= e {
                    if !self.objects.contains_key(&pk(cp, s)) {
                        found = s;
                        break;
                    }
                    s += step;
                }
                self.val_int = found;
                self.val_is_str = false;
            }
            FuncId::HitCheckObject => {
                let (obj_id, px, py) = (ai(0, 0), ai(1, 0) as f32, ai(2, 0) as f32);
                self.val_int = if let Some(o) = self.objects.get(&pk(self.cur_plane, obj_id)) {
                    let (rx, ry, rw, rh) = self.object_screen_rect(o, metrics);
                    i32::from(px >= rx && px <= rx + rw && py >= ry && py <= ry + rh)
                } else {
                    0
                };
                self.val_is_str = false;
            }

            // Object Groups (protdef.h:4803-4907)
            FuncId::SetObjectGroup => {
                // SetObjectGroup(id, anime_file, anim_min, anim_max, attr)
                let gid = ai(0, 0);
                let file = astr(1);
                let anim_min = ai(2, 0).max(0);
                let anim_max = ai(3, anim_min).max(anim_min);
                let attr = ai(4, 0);
                self.object_groups.insert(
                    pk(self.cur_plane, gid),
                    ObjectGroup {
                        id: gid,
                        plane_id: self.cur_plane,
                        file,
                        anim_min,
                        anim_max,
                        attr,
                        max_count: 64,
                        min_interval_ms: 80.0,
                        max_interval_ms: 250.0,
                        spawn_timer_ms: 0.0,
                        has_clip: false,
                        clip_rect: [0.0, 0.0, self.db.screen_width as f32, self.db.screen_height as f32],
                        min_x: 0.0,
                        min_y: -40.0,
                        max_x: self.db.screen_width as f32,
                        max_y: 0.0,
                        use_vector: false,
                        vx_min: -1.0,
                        vy_min: 1.5,
                        vx_max: 1.0,
                        vy_max: 3.5,
                        speed_min: 1.5,
                        speed_max: 3.5,
                        angle_min: 80.0,
                        angle_max: 100.0,
                        zoom_min: 70.0,
                        zoom_max: 110.0,
                        zoom_y_locked: true,
                        zoom_y_min: 70.0,
                        zoom_y_max: 110.0,
                        rot_min: 0.0,
                        rot_max: 360.0,
                        rot_speed_min: -45.0,
                        rot_speed_max: 45.0,
                        rotate_link: false,
                        shake_amp: 0.0,
                        shake_cycle_ms: 0.0,
                        fade_param: Tween::constant(100.0),
                        fade_type: FADE_ALPHA,
                        particles: Vec::new(),
                    },
                );
            }
            FuncId::DelObjectGroup => {
                let gid = ai(0, -1);
                let cp = self.cur_plane;
                if gid < 0 {
                    self.object_groups.retain(|_, g| g.plane_id != cp);
                } else {
                    self.object_groups.remove(&pk(cp, gid));
                }
            }
            FuncId::IntervalObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    let a = (ai(1, 10).max(1) * 10) as f32;
                    let b = (ai(2, 30).max(1) * 10) as f32;
                    g.min_interval_ms = a.min(b);
                    g.max_interval_ms = a.max(b);
                }
            }
            FuncId::ClipObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    let (l, t, r, b) = (ai(1, 0), ai(2, 0), ai(3, self.db.screen_width), ai(4, self.db.screen_height));
                    g.has_clip = !(l == 0 && t == 0 && r == 0 && b == 0);
                    g.clip_rect = [l as f32, t as f32, r as f32, b as f32];
                }
            }
            FuncId::MoveObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.min_x = ai(1, 0) as f32;
                    g.min_y = ai(2, 0) as f32;
                    g.max_x = ai(3, self.db.screen_width) as f32;
                    g.max_y = ai(4, 0) as f32;
                }
            }
            FuncId::MoveSpeedObjectGroup => {
                // protdef.h:4843: (id, vx_min, vx_max, vy_min, vy_max)
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.use_vector = false;
                    g.vx_min = ai(1, 0) as f32 / 100.0;
                    g.vx_max = ai(2, 0) as f32 / 100.0;
                    g.vy_min = ai(3, 100) as f32 / 100.0;
                    g.vy_max = ai(4, 200) as f32 / 100.0;
                }
            }
            FuncId::MoveVectorObjectGroup => {
                // protdef.h:4852: (id, speed_min, speed_max, angle_min, angle_max)
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.use_vector = true;
                    g.speed_min = ai(1, 100) as f32 / 100.0;
                    g.speed_max = ai(2, 200) as f32 / 100.0;
                    g.angle_min = ai(3, 90) as f32;
                    g.angle_max = ai(4, 90) as f32;
                }
            }
            FuncId::ZoomObjectGroup => {
                // protdef.h:4861: (id, zx_min, zx_max, zy_min = -1, zy_max = -1)
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.zoom_min = ai(1, 80) as f32;
                    g.zoom_max = ai(2, 120) as f32;
                    let zy0 = ai(3, -1);
                    let zy1 = ai(4, -1);
                    if zy0 < 0 && zy1 < 0 {
                        g.zoom_y_locked = true;
                        g.zoom_y_min = g.zoom_min;
                        g.zoom_y_max = g.zoom_max;
                    } else {
                        g.zoom_y_locked = false;
                        g.zoom_y_min = if zy0 >= 0 { zy0 as f32 } else { g.zoom_min };
                        g.zoom_y_max = if zy1 >= 0 { zy1 as f32 } else { g.zoom_max };
                    }
                }
            }
            FuncId::RotateObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.rot_min = ai(1, 0) as f32;
                    g.rot_max = ai(2, 360) as f32;
                }
            }
            FuncId::RotateSpeedObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    // 100 = 1 deg/frame @ 60fps = 60 deg/sec
                    g.rot_speed_min = ai(1, -30) as f32 * 0.6;
                    g.rot_speed_max = ai(2, 30) as f32 * 0.6;
                }
            }
            FuncId::ShakeObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.shake_amp = ai(2, 8) as f32;
                    g.shake_cycle_ms = (ai(3, 1).max(1) * 160) as f32;
                }
            }
            FuncId::FadeObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    let ft = ai(2, FADE_ALPHA);
                    let fp = ai(3, 100);
                    if ft != NOCHANGEVALUE {
                        g.fade_type = ft;
                    }
                    if fp != NOCHANGEVALUE {
                        g.fade_param.start_to(fp as f32, ai(1, 50));
                    }
                }
            }
            FuncId::RotateLinkObjectGroup => {
                if let Some(g) = self.object_groups.get_mut(&pk(self.cur_plane, ai(0, 0))) {
                    g.rotate_link = ai(1, 1) != 0;
                }
            }
            FuncId::IsExistObjectGroup => {
                self.val_int = i32::from(self.object_groups.contains_key(&pk(self.cur_plane, ai(0, 0))));
                self.val_is_str = false;
            }
            FuncId::SearchEmptyObjectGroup => {
                let (mut s, e, step) = (ai(0, 0), ai(1, 999), ai(2, 1).max(1));
                let cp = self.cur_plane;
                let mut found = -1;
                while s <= e {
                    if !self.object_groups.contains_key(&pk(cp, s)) {
                        found = s;
                        break;
                    }
                    s += step;
                }
                self.val_int = found;
                self.val_is_str = false;
            }
            FuncId::SetCallObject => {
                let cid = ai(0, 0);
                let sname = astr(1);
                let bank = ai(2, 0);
                self.call_objects.insert(cid, (sname, bank));
            }
            FuncId::DelCallObject => {
                let cid = ai(0, -1);
                if cid < 0 {
                    self.call_objects.clear();
                } else {
                    self.call_objects.remove(&cid);
                }
            }
            FuncId::IsExistCallObject => {
                self.val_int = i32::from(self.call_objects.contains_key(&ai(0, 0)));
                self.val_is_str = false;
            }

            // Planes (plane 0 is always the default base plane; negative args map to 0)
            FuncId::SetPlane => {
                let p = ai(0, 0).max(0);
                self.cur_plane = p;
                self.planes.entry(p).or_default();
            }
            FuncId::DelPlane => {
                let p = ai(0, -1);
                if p < 0 {
                    // protdef.h: -1 deletes all planes except plane 0.
                    let vks: Vec<i32> = self
                        .objects
                        .values()
                        .filter(|o| o.plane_id != 0 && matches!(o.kind, ObjectKind::Movie { .. }))
                        .map(|o| video_key(o.plane_id, o.id))
                        .collect();
                    for vk in vks {
                        self.videos.stop(vk);
                    }
                    self.planes.retain(|&k, _| k == 0);
                    self.planes.entry(0).or_default();
                    self.objects.retain(|_, o| o.plane_id == 0);
                    self.stands.retain(|_, s| s.plane_id == 0);
                    self.object_groups.retain(|_, g| g.plane_id == 0);
                    self.cur_plane = 0;
                } else if p > 0 {
                    let vks: Vec<i32> = self
                        .objects
                        .values()
                        .filter(|o| o.plane_id == p && matches!(o.kind, ObjectKind::Movie { .. }))
                        .map(|o| video_key(o.plane_id, o.id))
                        .collect();
                    for vk in vks {
                        self.videos.stop(vk);
                    }
                    self.planes.remove(&p);
                    self.objects.retain(|_, o| o.plane_id != p);
                    self.stands.retain(|_, s| s.plane_id != p);
                    self.object_groups.retain(|_, g| g.plane_id != p);
                    if self.cur_plane == p {
                        self.cur_plane = 0;
                    }
                }
            }
            FuncId::ShowPlane => {
                self.planes.entry(ai(0, 0)).or_default().visible = true;
            }
            FuncId::HidePlane => {
                self.planes.entry(ai(0, 0)).or_default().visible = false;
            }
            FuncId::MovePlane => {
                let (t, x, y, wait) = (ai(0, 0), ai(1, 0), ai(2, 0), ai(3, 0));
                let pl = self.planes.entry(self.cur_plane).or_default();
                if x != NOCHANGEVALUE {
                    let tx = rel_val(&pl.plane_x, 1, x, 0);
                    pl.plane_x.start_to(tx, t);
                }
                if y != NOCHANGEVALUE {
                    let ty = rel_val(&pl.plane_y, 2, y, 0);
                    pl.plane_y.start_to(ty, t);
                }
                if wait != 0 && (t & 0xFFFF) > 0 && !self.fast_forward_waits {
                    self.wait_visual_fx = true;
                }
            }
            FuncId::WaitPlane => {
                let active = self
                    .planes
                    .values()
                    .any(|p| p.plane_x.is_active() || p.plane_y.is_active());
                if active && !self.fast_forward_waits {
                    self.wait_visual_fx = true;
                }
            }
            FuncId::GetPlaneNo => {
                self.val_int = self.cur_plane;
                self.val_is_str = false;
            }
            FuncId::GetPlaneCount => {
                self.val_int = self.planes.len() as i32;
                self.val_is_str = false;
            }

            // Audio
            FuncId::BGMPlay => {
                self.play_bgm_by_no(ai(0, -1), ai(1, 100), 0, 100);
            }
            FuncId::BGMFadePlay => {
                let (dur, _) = decode_nexas_time(ai(1, 100));
                self.play_bgm_by_no(ai(0, -1), ai(2, 100), dur as i32, ai(3, 0));
            }
            FuncId::BGMFadeOut => {
                let (dur, _) = decode_nexas_time(ai(0, 100));
                if let Ok(mut a) = self.audio.lock() {
                    a.fade_bgm(0, dur as i32, true);
                }
            }
            FuncId::BGMFade => {
                let (dur, _) = decode_nexas_time(ai(0, 100));
                if let Ok(mut a) = self.audio.lock() {
                    a.fade_bgm(ai(1, 100), dur as i32, false);
                }
            }
            FuncId::BGMSyncCrossFade => {
                let (dur, _) = decode_nexas_time(ai(1, 100));
                self.play_bgm_by_no(ai(0, -1), 100, dur as i32, 0);
            }
            FuncId::BGMStop => {
                if let Ok(mut a) = self.audio.lock() {
                    a.stop_bgm();
                }
            }
            FuncId::WaitBGM => {
                let fading = self.audio.lock().map(|a| a.is_bgm_fading()).unwrap_or(false);
                if fading {
                    self.wait_bgm = true;
                }
            }
            FuncId::GetBGMNo => {
                self.val_int = self.audio.lock().map(|a| a.current_bgm_no()).unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::BGMLoop | FuncId::BGMPan | FuncId::BGMSpeed | FuncId::BGMRestart => {}

            FuncId::SEPlay => {
                let fname = astr(0);
                let (vol, pan, spd, wait) = (ai(1, 100), ai(2, 0), ai(3, 100), ai(4, 0));
                if let Some(dec) = self.load_decoded_audio(&fname) {
                    if let Ok(mut a) = self.audio.lock() {
                        a.play_se_oneshot(dec, vol, pan, spd);
                    }
                    if wait != 0 {
                        self.wait_se = -1;
                        self.wait_se_can_skip = false;
                    }
                }
            }
            FuncId::SELoopPlay => {
                // protdef.h:5165: SELoopPlay(id, file, vol=100, pan=0, spd=100, no_loop=0, loop_pos=0, stream=0)
                let (ch, fname, vol, pan, spd, no_loop, loop_pos) = (
                    ai(0, 0),
                    astr(1),
                    ai(2, 100),
                    ai(3, 0),
                    ai(4, 100),
                    ai(5, 0),
                    ai(6, 0).max(0) as usize,
                );
                let looping = no_loop == 0;
                if let Some(dec) = self.load_decoded_audio(&fname) {
                    if let Ok(mut a) = self.audio.lock() {
                        a.play_se_channel(ch, dec, looping, loop_pos, vol, 0, vol, pan, spd);
                    }
                }
            }
            FuncId::SEFadePlay => {
                // protdef.h:5181: SEFadePlay(id, file, time=SLOW, end_v=100, start_v=0, pan=0, spd=100, no_loop=0, loop_pos=0, stream=0)
                let (ch, fname, time, end_v, start_v, pan, spd, no_loop, loop_pos) = (
                    ai(0, 0),
                    astr(1),
                    ai(2, 100),
                    ai(3, 100),
                    ai(4, 0),
                    ai(5, 0),
                    ai(6, 100),
                    ai(7, 0),
                    ai(8, 0).max(0) as usize,
                );
                let looping = no_loop == 0;
                let (dur, _) = decode_nexas_time(time);
                if let Some(dec) = self.load_decoded_audio(&fname) {
                    if let Ok(mut a) = self.audio.lock() {
                        a.play_se_channel(
                            ch,
                            dec,
                            looping,
                            loop_pos,
                            end_v,
                            dur as i32,
                            start_v,
                            pan,
                            spd,
                        );
                    }
                }
            }
            FuncId::SEFadeOut => {
                // protdef.h:5196: SEFadeOut(id=-1, time=SLOW, wait=0)
                let (ch, time, wait) = (ai(0, -1), ai(1, 100), ai(2, 0));
                let (dur, _) = decode_nexas_time(time);
                if let Ok(mut a) = self.audio.lock() {
                    a.fade_se(ch, 0, dur as i32, true);
                }
                if wait != 0 && dur > 0.0 && !self.fast_forward_waits {
                    self.wait_se = ch;
                }
            }
            FuncId::SEFade => {
                let (ch, time, vol) = (ai(0, 0), ai(1, 100), ai(2, 100));
                let (dur, _) = decode_nexas_time(time);
                if let Ok(mut a) = self.audio.lock() {
                    a.fade_se(ch, vol, dur as i32, false);
                }
            }
            FuncId::SEStop => {
                if let Ok(mut a) = self.audio.lock() {
                    a.stop_se(ai(0, -1));
                }
            }
            FuncId::WaitSE => {
                let ch = ai(0, -1);
                let can_skip = ai(1, 0) != 0;
                // If waiting on a one-shot OP track while a foreground movie object is active,
                // disable movie looping so the video holds its final frame instead of seeking back to 0:00.
                if ch < 0 && self.has_foreground_movie_object() {
                    for o in self.objects.values_mut() {
                        if !o.hidden && (o.attr & OBJATTR_BG_MOVIE) == 0 {
                            if let ObjectKind::Movie { looping, .. } = &mut o.kind {
                                *looping = false;
                                self.videos.set_looping(video_key(o.plane_id, o.id), false);
                            }
                        }
                    }
                }
                if self.audio.lock().map(|a| a.is_se_playing(ch)).unwrap_or(false) {
                    self.wait_se = ch;
                    self.wait_se_can_skip = can_skip;
                } else if ch < 0 && self.has_foreground_movie_object() {
                    if let Some(o) = self.objects.values().find(|o| {
                        !o.hidden
                            && matches!(o.kind, ObjectKind::Movie { .. })
                            && (o.attr & OBJATTR_BG_MOVIE) == 0
                    }) {
                        self.wait_movie_obj_id = video_key(o.plane_id, o.id);
                        self.wait_movie_can_skip = true;
                    }
                }
            }
            FuncId::IsExistSE => {
                let ch = ai(0, 0);
                self.val_int = i32::from(
                    self.audio.lock().map(|a| a.is_se_playing(ch)).unwrap_or(false),
                );
                self.val_is_str = false;
            }
            FuncId::SEPan | FuncId::SESpeed => {}

            FuncId::SystemSEPlay => self.play_system_se(ai(0, 0)),
            FuncId::SystemSEStop => {
                if let Ok(mut a) = self.audio.lock() {
                    a.stop_system_se();
                }
            }
            FuncId::WaitSystemSE => {}

            FuncId::VoicePlay => {
                // protdef.h:5293: VoicePlay(char_no, file, simultaneous=0)
                // arg2 is simultaneous playback flag, NOT wait_voice.
                self.play_voice_file_ex(&astr(1), ai(2, 0) != 0);
            }
            FuncId::VoiceStop => self.audio_stop_voice(),
            FuncId::WaitVoice => {
                if self.audio.lock().map(|a| a.is_voice_playing()).unwrap_or(false) {
                    self.wait_voice = true;
                }
            }
            FuncId::LoopVoicePlay | FuncId::LoopVoiceFadePlay => {
                let (ch, fname) = (ai(0, 0), astr(1));
                let (vol, fade_ms) = if id == FuncId::LoopVoiceFadePlay {
                    let (d, _) = decode_nexas_time(ai(2, 100));
                    (ai(3, 100), d as i32)
                } else {
                    (ai(2, 100), 0)
                };
                if let Some(dec) = self.load_decoded_audio(&fname) {
                    if let Ok(mut a) = self.audio.lock() {
                        a.play_loop_voice(ch, dec, vol, fade_ms);
                    }
                }
            }
            FuncId::LoopVoiceStop | FuncId::LoopVoiceFadeOut => {
                if let Ok(mut a) = self.audio.lock() {
                    a.stop_loop_voice(ai(0, -1));
                }
            }
            FuncId::LoopVoiceFade | FuncId::WaitLoopVoice | FuncId::IsExistLoopVoice => {
                self.val_int = 0;
                self.val_is_str = false;
            }
            FuncId::SystemVoicePlay => {
                let idx = ai(0, 0) as usize;
                if let Some(f) = self.db.system_voice_files.get(idx).cloned() {
                    if let Some(dec) = self.load_decoded_audio(&f) {
                        if let Ok(mut a) = self.audio.lock() {
                            a.play_system_voice(dec);
                        }
                    }
                }
            }
            FuncId::SystemVoicePlayFile => {
                if let Some(dec) = self.load_decoded_audio(&astr(0)) {
                    if let Ok(mut a) = self.audio.lock() {
                        a.play_system_voice(dec);
                    }
                }
            }
            FuncId::SystemVoiceStop => {
                if let Ok(mut a) = self.audio.lock() {
                    a.stop_system_voice();
                }
            }
            FuncId::WaitSystemVoice | FuncId::GetSystemVoiceCharaNo => {
                self.val_int = 0;
                self.val_is_str = false;
            }

            // Strings
            FuncId::InsertString => {
                let (s, pos, ins) = (astr(0), ai(1, 0).max(0) as usize, astr(2));
                let mut chars: Vec<char> = s.chars().collect();
                let idx = pos.min(chars.len());
                let mut out: String = chars.drain(..idx).collect();
                out.push_str(&ins);
                out.extend(chars);
                self.val_str = out;
                self.val_is_str = true;
            }
            FuncId::EraseString => {
                let (s, pos, len) = (astr(0), ai(1, 0).max(0) as usize, ai(2, 0).max(0) as usize);
                let chars: Vec<char> = s.chars().collect();
                let start = pos.min(chars.len());
                let end = (start + len).min(chars.len());
                let mut out: String = chars[..start].iter().collect();
                out.extend(&chars[end..]);
                self.val_str = out;
                self.val_is_str = true;
            }
            FuncId::SubString => {
                let (s, pos, len) = (astr(0), ai(1, 0).max(0) as usize, ai(2, 0).max(0) as usize);
                self.val_str = s.chars().skip(pos).take(len).collect();
                self.val_is_str = true;
            }
            FuncId::FindString => {
                let (s, needle) = (astr(0), astr(1));
                self.val_int = s
                    .find(&needle)
                    .map(|byte_idx| s[..byte_idx].chars().count() as i32)
                    .unwrap_or(-1);
                self.val_is_str = false;
            }
            FuncId::StartsWithString => {
                self.val_int = i32::from(astr(0).starts_with(&astr(1)));
                self.val_is_str = false;
            }
            FuncId::EndsWithString => {
                self.val_int = i32::from(astr(0).ends_with(&astr(1)));
                self.val_is_str = false;
            }
            FuncId::GetStringLength => {
                self.val_int = astr(0).chars().count() as i32;
                self.val_is_str = false;
            }
            FuncId::SplitString => {
                let (s, delim, idx) = (astr(0), astr(1), ai(2, 0).max(0) as usize);
                self.val_str = if delim.is_empty() {
                    if idx == 0 { s } else { String::new() }
                } else {
                    s.split(&delim).nth(idx).unwrap_or("").to_owned()
                };
                self.val_is_str = true;
            }
            FuncId::GetStringSplitMax => {
                let (s, delim) = (astr(0), astr(1));
                self.val_int = if delim.is_empty() {
                    1
                } else {
                    s.split(&delim).count() as i32
                };
                self.val_is_str = false;
            }

            FuncId::IsChangePlayerName => {
                let slot = ai(0, 0).clamp(0, 2) as usize;
                self.val_int = i32::from(self.player_name_changed[slot]);
                self.val_is_str = false;
            }
            FuncId::GetLanguageConfigUI => {
                self.val_int = self.persistent.config.ui_language.max(1);
                self.val_is_str = false;
            }
            FuncId::GetLanguageSaveScript => {
                self.val_int = self.persistent.config.script_language.max(1);
                self.val_is_str = false;
            }
            FuncId::GetLanguageOS => {
                self.val_int = 1; // LANGUAGE_JP
                self.val_is_str = false;
            }
            FuncId::ConstaEnable => {
                self.consta_enabled = true;
            }
            FuncId::ConstaDisable => {
                self.consta_enabled = false;
            }
            FuncId::ConstaAddPost => {
                let pid = astr(0).trim().to_owned();
                if !pid.is_empty() {
                    if !self.consta_session_posts.iter().any(|p| p.eq_ignore_ascii_case(&pid)) {
                        self.consta_session_posts.push(pid.clone());
                    }
                    if !self.persistent.consta_posts.iter().any(|p| p.eq_ignore_ascii_case(&pid)) {
                        self.persistent.consta_posts.push(pid);
                        self.saves.save_global(&self.persistent);
                    }
                }
            }
            FuncId::ConstaIsRead => {
                let pid = astr(0).trim().to_owned();
                let is_read = self
                    .persistent
                    .consta_read_posts
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&pid));
                self.val_int = i32::from(is_read);
                self.val_is_str = false;
            }
            FuncId::ConstaHasUnread => {
                self.val_int = i32::from(self.consta_has_unread());
                self.val_is_str = false;
            }

            // AsyncStand task list builtins (protdef.h:3140..3300)
            FuncId::ClearAsyncStand | FuncId::ClearTaskAsyncStand => {
                let slot = ai(0, 0);
                let tid = ai(1, -1);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    if tid < 0 {
                        st.async_tasks.clear();
                    } else {
                        st.async_tasks.remove(&tid);
                    }
                }
            }
            FuncId::StartAsyncStand => {
                let slot = ai(0, 0);
                let tid = ai(1, -1);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    for (&k, tr) in &mut st.async_tasks {
                        if tid < 0 || k == tid {
                            tr.running = true;
                            tr.finished = false;
                            tr.pc = 0;
                            tr.timer_ms = 0.0;
                            tr.jump_counts.clear();
                        }
                    }
                }
            }
            FuncId::EndAsyncStand => {
                let slot = ai(0, 0);
                let tid = ai(1, -1);
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    for (&k, tr) in &mut st.async_tasks {
                        if tid < 0 || k == tid {
                            tr.running = false;
                            tr.finished = true;
                        }
                    }
                }
            }
            FuncId::MoveTaskAsyncStand
            | FuncId::MoveAddTaskAsyncStand
            | FuncId::ZoomTaskAsyncStand
            | FuncId::RotateTaskAsyncStand
            | FuncId::TurnTaskAsyncStand
            | FuncId::ShakeTaskAsyncStand
            | FuncId::FadeTaskAsyncStand
            | FuncId::SleepTaskAsyncStand
            | FuncId::SleepRandomTaskAsyncStand
            | FuncId::JumpTaskAsyncStand
            | FuncId::StopTaskAsyncStand
            | FuncId::DelTaskAsyncStand => {
                let slot = ai(0, 0);
                let tid = ai(1, 0);
                let step = match id {
                    FuncId::MoveTaskAsyncStand => AsyncTaskStep::Move {
                        time: ai(2, 0),
                        x: ai(3, NOCHANGEVALUE),
                        rel_x: is_rel(3),
                        y: ai(4, NOCHANGEVALUE),
                        rel_y: is_rel(4),
                    },
                    FuncId::MoveAddTaskAsyncStand => AsyncTaskStep::MoveAdd {
                        time: ai(2, 0),
                        dx: ai(3, NOCHANGEVALUE),
                        dy: ai(4, NOCHANGEVALUE),
                    },
                    FuncId::ZoomTaskAsyncStand => AsyncTaskStep::Zoom {
                        time: ai(2, 0),
                        zx: ai(3, 100),
                        rel_zx: is_rel(3),
                        zy: ai(4, 100),
                        rel_zy: is_rel(4),
                    },
                    FuncId::RotateTaskAsyncStand => AsyncTaskStep::Rotate {
                        time: ai(2, 0),
                        angle: ai(3, 0),
                    },
                    FuncId::TurnTaskAsyncStand => AsyncTaskStep::Turn {
                        time: ai(2, 0),
                        rx: ai(3, 0),
                        ry: ai(4, 0),
                    },
                    FuncId::ShakeTaskAsyncStand => AsyncTaskStep::Shake {
                        time: ai(2, 50),
                        mode: ai(3, 1),
                        amp: ai(4, 8),
                        period: ai(5, 1),
                    },
                    FuncId::FadeTaskAsyncStand => AsyncTaskStep::Fade {
                        time: ai(2, 50),
                        ftype: ai(3, FADE_ALPHA),
                        rel_ft: is_rel(3),
                        fval: ai(4, 100),
                        rel_fv: is_rel(4),
                    },
                    FuncId::SleepTaskAsyncStand => AsyncTaskStep::Sleep { time: ai(2, 0) },
                    FuncId::SleepRandomTaskAsyncStand => AsyncTaskStep::SleepRandom {
                        min_time: ai(2, 0),
                        max_time: ai(3, 0),
                    },
                    FuncId::JumpTaskAsyncStand => AsyncTaskStep::Jump {
                        target_idx: ai(2, 0).max(0) as usize,
                        max_loops: ai(3, -1),
                    },
                    FuncId::StopTaskAsyncStand => AsyncTaskStep::Stop,
                    _ => AsyncTaskStep::Delete,
                };
                if let Some(st) = self.stands.get_mut(&pk(self.cur_plane, slot)) {
                    st.async_tasks
                        .entry(tid)
                        .or_insert_with(AsyncTaskTrack::default)
                        .steps
                        .push(step);
                }
            }
            FuncId::WaitEndAsyncStand => {
                let slot = ai(0, 0);
                let tid = ai(1, -1);
                let done = self.stands.get(&pk(self.cur_plane, slot)).is_none_or(|st| {
                    if tid < 0 {
                        st.async_tasks.values().any(|t| t.finished) || st.async_tasks.is_empty()
                    } else {
                        st.async_tasks.get(&tid).is_none_or(|t| t.finished)
                    }
                });
                self.val_int = i32::from(done);
                self.val_is_str = false;
            }

            // AsyncObject task list builtins (protdef.h:4580..4780)
            FuncId::ClearAsyncObject | FuncId::ClearTaskAsyncObject => {
                let obj_id = ai(0, 0);
                let tid = ai(1, -1);
                if let Some(obj) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    if tid < 0 {
                        obj.async_tasks.clear();
                    } else {
                        obj.async_tasks.remove(&tid);
                    }
                }
            }
            FuncId::StartAsyncObject => {
                let obj_id = ai(0, 0);
                let tid = ai(1, -1);
                if let Some(obj) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    for (&k, tr) in &mut obj.async_tasks {
                        if tid < 0 || k == tid {
                            tr.running = true;
                            tr.finished = false;
                            tr.pc = 0;
                            tr.timer_ms = 0.0;
                            tr.jump_counts.clear();
                        }
                    }
                }
            }
            FuncId::EndAsyncObject => {
                let obj_id = ai(0, 0);
                let tid = ai(1, -1);
                if let Some(obj) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    for (&k, tr) in &mut obj.async_tasks {
                        if tid < 0 || k == tid {
                            tr.running = false;
                            tr.finished = true;
                        }
                    }
                }
            }
            FuncId::MoveTaskAsyncObject
            | FuncId::MoveAddTaskAsyncObject
            | FuncId::MoveAddExTaskAsyncObject
            | FuncId::ZoomTaskAsyncObject
            | FuncId::RotateTaskAsyncObject
            | FuncId::TurnTaskAsyncObject
            | FuncId::ShakeTaskAsyncObject
            | FuncId::FadeTaskAsyncObject
            | FuncId::HideTaskAsyncObject
            | FuncId::AnimeTaskAsyncObject
            | FuncId::SEPlayTaskAsyncObject
            | FuncId::SleepTaskAsyncObject
            | FuncId::SleepRandomTaskAsyncObject
            | FuncId::JumpTaskAsyncObject
            | FuncId::StopTaskAsyncObject
            | FuncId::DelTaskAsyncObject => {
                let obj_id = ai(0, 0);
                let tid = ai(1, 0);
                let step = match id {
                    FuncId::MoveTaskAsyncObject => AsyncTaskStep::Move {
                        time: ai(2, 0),
                        x: ai(3, NOCHANGEVALUE),
                        rel_x: is_rel(3),
                        y: ai(4, NOCHANGEVALUE),
                        rel_y: is_rel(4),
                    },
                    FuncId::MoveAddTaskAsyncObject | FuncId::MoveAddExTaskAsyncObject => {
                        AsyncTaskStep::MoveAdd {
                            time: ai(2, 0),
                            dx: ai(3, NOCHANGEVALUE),
                            dy: ai(4, NOCHANGEVALUE),
                        }
                    }
                    FuncId::ZoomTaskAsyncObject => AsyncTaskStep::Zoom {
                        time: ai(2, 0),
                        zx: ai(3, 100),
                        rel_zx: is_rel(3),
                        zy: ai(4, 100),
                        rel_zy: is_rel(4),
                    },
                    FuncId::RotateTaskAsyncObject => AsyncTaskStep::Rotate {
                        time: ai(2, 0),
                        angle: ai(3, 0),
                    },
                    FuncId::TurnTaskAsyncObject => AsyncTaskStep::Turn {
                        time: ai(2, 0),
                        rx: ai(3, 0),
                        ry: ai(4, 0),
                    },
                    FuncId::ShakeTaskAsyncObject => AsyncTaskStep::Shake {
                        time: ai(2, 50),
                        mode: ai(3, 1),
                        amp: ai(4, 8),
                        period: ai(5, 1),
                    },
                    FuncId::FadeTaskAsyncObject => AsyncTaskStep::Fade {
                        time: ai(2, 50),
                        ftype: ai(3, FADE_ALPHA),
                        rel_ft: is_rel(3),
                        fval: ai(4, 100),
                        rel_fv: is_rel(4),
                    },
                    FuncId::HideTaskAsyncObject => AsyncTaskStep::Hide {
                        hidden: ai(2, 0) != 0,
                    },
                    FuncId::AnimeTaskAsyncObject => AsyncTaskStep::Anime {
                        time: ai(2, 0),
                        anim_no: ai(3, -1),
                        pat_no: ai(4, -1),
                    },
                    FuncId::SEPlayTaskAsyncObject => AsyncTaskStep::SEPlay {
                        file: astr(2),
                        wait_time: ai(3, -1),
                    },
                    FuncId::SleepTaskAsyncObject => AsyncTaskStep::Sleep { time: ai(2, 0) },
                    FuncId::SleepRandomTaskAsyncObject => AsyncTaskStep::SleepRandom {
                        min_time: ai(2, 0),
                        max_time: ai(3, 0),
                    },
                    FuncId::JumpTaskAsyncObject => AsyncTaskStep::Jump {
                        target_idx: ai(2, 0).max(0) as usize,
                        max_loops: ai(3, -1),
                    },
                    FuncId::StopTaskAsyncObject => AsyncTaskStep::Stop,
                    _ => AsyncTaskStep::Delete,
                };
                if let Some(obj) = self.objects.get_mut(&pk(self.cur_plane, obj_id)) {
                    obj.async_tasks
                        .entry(tid)
                        .or_insert_with(AsyncTaskTrack::default)
                        .steps
                        .push(step);
                }
            }
            FuncId::WaitEndAsyncObject => {
                let obj_id = ai(0, 0);
                let tid = ai(1, -1);
                let done = self.objects.get(&pk(self.cur_plane, obj_id)).is_none_or(|obj| {
                    if tid < 0 {
                        obj.async_tasks.values().any(|t| t.finished) || obj.async_tasks.is_empty()
                    } else {
                        obj.async_tasks.get(&tid).is_none_or(|t| t.finished)
                    }
                });
                self.val_int = i32::from(done);
                self.val_is_str = false;
            }

            // Heroine Produce / Ikusei builtins (Seifuku Kanojo 2+)
            FuncId::ProduceEnable => {
                self.produce_enabled = true;
                self.produce_id = ai(0, 0);
            }
            FuncId::ProduceDisable => {
                self.produce_enabled = false;
                self.produce_id = -1;
            }
            FuncId::ProduceSelect => {
                let pid = ai(0, 0).max(0) as usize;
                self.auto_mode = false;
                self.skip_mode = false;
                if self.fast_forward_waits || pid >= self.db.produce_select_items.len() {
                    let has_touch = self
                        .db
                        .produce_touch_items
                        .get(pid)
                        .is_some_and(|arr| arr.iter().any(|c| !c.label.is_empty() || c.item_idx > 0));
                    self.commit_produce_selection(pid, 0, 0, has_touch);
                } else {
                    self.overlay = OverlayState::ProduceMenu {
                        produce_id: pid,
                        selected_item: 0,
                        selected_touch: 0,
                        picking_touch: false,
                    };
                }
            }
            FuncId::ProduceShowResult => {
                let l_add = *self.flags.get(&152).unwrap_or(&0);
                let f_add = *self.flags.get(&153).unwrap_or(&0);
                if l_add != 0 || f_add != 0 {
                    self.show_info_message(
                        format!("ラブラブ度 +{l_add}% / フォロワー +{f_add}"),
                        InfoMsgKind::Special,
                    );
                }
            }
            FuncId::ProduceCommitFlags => {
                // Exact flag commit matching SEIFUKU2.exe 0x64e380:
                // flg[148] += flg[152]; flg[149] += flg[153];
                // if flg[150] == 0 { flg[150] = flg[154]; }
                // flg[152..=154] = 0;
                let l_add = *self.flags.get(&152).unwrap_or(&0);
                let f_add = *self.flags.get(&153).unwrap_or(&0);
                let c_add = *self.flags.get(&154).unwrap_or(&0);
                *self.flags.entry(148).or_insert(0) += l_add;
                *self.flags.entry(149).or_insert(0) += f_add;
                if *self.flags.get(&150).unwrap_or(&0) == 0 {
                    self.flags.insert(150, c_add);
                }
                self.flags.insert(152, 0);
                self.flags.insert(153, 0);
                self.flags.insert(154, 0);
            }
            FuncId::ProduceShowHud => {
                self.produce_hud = ProduceHudState {
                    visible: true,
                    love: ai(0, 0),
                    follow: ai(1, 0),
                };
            }
            FuncId::ProduceHideHud => {
                self.produce_hud.visible = false;
            }
        }
    }

    fn commit_produce_selection(
        &mut self,
        produce_id: usize,
        selected_item: usize,
        selected_touch: usize,
        has_touch: bool,
    ) {
        let mut love_delta = 0i32;
        let mut follow_delta = 0i32;
        if let Some(arr) = self.db.produce_select_items.get(produce_id) {
            if let Some(ch) = arr.get(selected_item) {
                if ch.item_idx >= 0 {
                    if let Some(it) = self.db.produce_items.get(ch.item_idx as usize) {
                        love_delta += it.love_delta;
                        follow_delta += it.follow_delta;
                    }
                }
            }
        }
        if has_touch {
            if let Some(arr) = self.db.produce_touch_items.get(produce_id) {
                if let Some(ch) = arr.get(selected_touch) {
                    if ch.item_idx >= 0 {
                        if let Some(it) = self.db.produce_items.get(ch.item_idx as usize) {
                            love_delta += it.love_delta;
                            follow_delta += it.follow_delta;
                        }
                    }
                }
            }
        }
        self.flags.insert(152, love_delta);
        self.flags.insert(153, follow_delta);
        self.overlay = OverlayState::None;
        self.val_int = selected_item as i32;
        self.val_is_str = false;
    }

    /// Incrementally append an `AddMessage` fragment matching native `CMessageWindow::AddMessage` (`0x694060`/`0x6cc180`):
    /// preserves `revealed_chars`, `next_event_token_idx`, active voice, and updates the last BackLog entry in-place.
    fn append_message(&mut self, more: String) {
        if more.is_empty() {
            return;
        }
        let prev_char_count = self.message.parsed.total_chars;
        let new_voice = append_message_segment(
            &mut self.message.parsed,
            &more,
            &self.player_names,
            &self.player_name_changed,
        );
        self.message.raw_message.push_str(&more);

        let backlog_only_dummy = !self.message.window_open && self.message.parsed.has_d_tag;
        if !backlog_only_dummy
            && !self.message.parsed.text.is_empty()
            && self.faded_out_black
            && !self.transition.is_active()
        {
            self.faded_out_black = false;
        }
        if !backlog_only_dummy {
            if let Some(vid) = new_voice {
                self.play_voice_file(&vid);
            }
        }

        // Preserve already-revealed chars from the preceding segment; clamp up to at least prev_char_count
        // if the user or instant-reveal already finished the prior segment.
        let speed = self
            .message
            .parsed
            .text_speed_override
            .unwrap_or(self.persistent.config.text_speed);
        let already_fast = self.message.is_already_read && self.config_opt("msg_chk_21", 0) != 0;
        let instant = backlog_only_dummy
            || speed >= 32
            || already_fast
            || self.skip_mode
            || self.ctrl_held
            || self.message.instant_reveal_active;
        if instant {
            self.message.revealed_chars = self.message.parsed.total_chars as f32;
        } else if self.message.revealed_chars < prev_char_count as f32 {
            // Keep typing smoothly from wherever revealed_chars currently is!
        }
        self.message.windowless_active =
            !backlog_only_dummy && !self.message.window_open && !self.message.parsed.text.is_empty();
        self.message.waiting_click = !self.message.parsed.no_wait || backlog_only_dummy;
        self.auto_timer_ms = 0.0;
        self.process_message_inline_events(instant);

        // Update the last BackLog entry in-place (matching SEIFUKU2.exe 0x6940dc..0x69410b)
        if !self.message.parsed.text.is_empty() {
            if let Some(last) = self.backlog.last_mut() {
                last.text = self.message.parsed.text.clone();
                if last.voice_id.is_empty() && !self.message.parsed.voice_id.is_empty() {
                    last.voice_id = self.message.parsed.voice_id.clone();
                }
            } else {
                let snap = self.create_save_data(999);
                self.backlog.push(BackLogEntry {
                    speaker: self.message.parsed.speaker.clone(),
                    text: self.message.parsed.text.clone(),
                    voice_id: self.message.parsed.voice_id.clone(),
                    face_file: self.message.face_file.clone(),
                    char_no: self.message.char_no,
                    snapshot: Some(Box::new(snap)),
                });
            }
        }
    }

    fn set_message(
        &mut self,
        char_no: i32,
        stand_no: i32,
        raw_speaker: String,
        raw_message: String,
        no_wait: bool,
    ) {
        let mut parsed = format_message_with_names(
            &raw_speaker,
            &raw_message,
            &self.player_names,
            &self.player_name_changed,
        );
        if no_wait {
            parsed.no_wait = true;
        }
        // Resolve face graphic from StandDef if stand_no >= 0, AND link on-stage stand expression
        // when `system.dat` `立ちキャラを顔グラとリンクさせるか` (`link_stand_to_face`) is enabled.
        // Message Window uses `face_prefix + face_file` (e.g. BF_*.png bust-up), while BackLog
        // uses raw `face_file` (e.g. F_*.png zoomed square face matching FaceFrame 180x180 / 120x120).
        let mut face_file = String::new();
        let mut backlog_face_file = String::new();
        if stand_no >= 0 {
            if let Some(st_def) = self.db.stands.get(stand_no as usize).cloned() {
                if !st_def.face_file.is_empty() {
                    let cand = format!("{}{}", self.db.ui.face_prefix, st_def.face_file);
                    face_file = if self.vfs.read_image(&cand).is_some() {
                        cand
                    } else {
                        st_def.face_file.clone()
                    };
                    backlog_face_file = if self.vfs.read_image(&st_def.face_file).is_some() {
                        st_def.face_file.clone()
                    } else {
                        face_file.clone()
                    };
                }
                if self.db.link_stand_to_face && !st_def.spm_file.is_empty() {
                    let target_char = if st_def.char_no >= 0 {
                        st_def.char_no
                    } else {
                        char_no
                    };
                    if target_char >= 0 {
                        for st in self.stands.values_mut() {
                            if st.char_no == target_char && !st.delete_on_fade_end {
                                st.stand_no = stand_no;
                                st.spm_file = st_def.spm_file.clone();
                                st.anim_no = st_def.anim_no;
                                st.pat_no = st_def.pat_no;
                            }
                        }
                    }
                }
            }
        }

        // A `@d` tag when the message window is closed (e.g. LIME phonechat after DelWindow)
        // is a dummy/backlog-only message: the script already rendered the text via objects
        // and played the voice via VoicePlay, so suppress both windowless overlay & duplicate voice.
        let backlog_only_dummy = !self.message.window_open && parsed.has_d_tag;
        if !backlog_only_dummy && !parsed.text.is_empty() && self.faded_out_black && !self.transition.is_active() {
            self.faded_out_black = false;
        }

        // Play voice embedded via @v... tag.
        if !backlog_only_dummy && !parsed.voice_id.is_empty() {
            self.play_voice_file(&parsed.voice_id);
        }

        // Track already-read hash
        let read_key = fnv1a_lower_hash(&format!(
            "{}:{}:{}:{}",
            self.cur_script_name, self.cur_bank, self.pc, parsed.text
        ));
        let is_already_read = self.persistent.read_messages.contains(&read_key);
        self.persistent.read_messages.insert(read_key);

        // Preserve `!window_open` when the script called DelWindow() before SetMessage().
        // (e.g. Seifuku 0001_1 blurred classroom scene) -> renders windowless centered text,
        // EXCEPT when `@d` marks it as a backlog-only dummy line (e.g. LIME phonechat).
        self.message.windowless_active =
            !backlog_only_dummy && !self.message.window_open && !parsed.text.is_empty();
        self.message.char_no = char_no;
        self.message.stand_no = stand_no;
        self.message.face_file = face_file.clone();
        self.message.raw_speaker = raw_speaker;
        self.message.raw_message = raw_message;
        let already_fast = is_already_read && self.config_opt("msg_chk_21", 0) != 0;
        let instant = backlog_only_dummy
            || self.persistent.config.text_speed >= 32
            || already_fast
            || self.skip_mode
            || self.ctrl_held;
        self.message.revealed_chars = if instant {
            parsed.total_chars as f32
        } else {
            0.0
        };
        self.message.pause_timer_ms = 0.0;
        self.message.mid_wait_click = false;
        self.message.mid_wait_is_page = false;
        self.message.next_event_token_idx = 0;
        self.message.instant_reveal_active = false;
        let bl_speaker = parsed.speaker.clone();
        let bl_text = parsed.text.clone();
        let bl_voice = parsed.voice_id.clone();
        self.message.parsed = parsed;
        self.message.is_already_read = is_already_read;
        self.message.wait_icon_timer_ms = 0.0;
        self.message.waiting_click = !self.message.parsed.no_wait || backlog_only_dummy;
        self.auto_timer_ms = 0.0;

        // Trigger any leading inline events (@d / @h / @t at position 0)
        self.process_message_inline_events(instant);

        // Capture VM and scene snapshot into BackLog for QuickJump.
        if !bl_text.is_empty() {
            let snap = self.create_save_data(999);
            self.backlog.push(BackLogEntry {
                speaker: bl_speaker,
                text: bl_text,
                voice_id: bl_voice,
                face_file: backlog_face_file,
                char_no,
                snapshot: Some(Box::new(snap)),
            });
            if self.backlog.len() > 200 {
                self.backlog.remove(0);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_stand(
        &mut self,
        slot: i32,
        stand_no: i32,
        custom_pos: Option<(f32, f32, f32)>,
        move_dir: i32,
        time: i32,
        no_wait: i32,
        filter: i32,
        r: i32,
        g: i32,
        b: i32,
    ) {
        let Some(def) = self.db.stands.get(stand_no as usize).cloned() else {
            return;
        };
        let sp = self.db.get_stand_pos(slot);
        let (bx, by, zoom) = custom_pos.unwrap_or((sp.x as f32, sp.y as f32, 100.0));
        let existing_same_char = self
            .stands
            .get(&pk(self.cur_plane, slot))
            .filter(|e| !e.delete_on_fade_end && e.char_no == def.char_no && move_dir == 0)
            .cloned();

        let is_brand_new = existing_same_char.is_none();
        let mut st = if let Some(mut prev) = existing_same_char {
            // Smoothly update pose/expression on an already-displayed stand without blinking to alpha 0.
            prev.plane_id = self.cur_plane;
            prev.stand_no = stand_no;
            prev.spm_file = def.spm_file;
            prev.anim_no = def.anim_no;
            prev.pat_no = def.pat_no;
            if let Some((cx, cy, cz)) = custom_pos {
                prev.base_x = cx;
                prev.base_y = cy + self.db.stand_add_y as f32;
                prev.zoom_x = Tween::constant(cz);
                prev.zoom_y = Tween::constant(cz);
            }
            prev.filter = filter;
            prev.filter_r = r;
            prev.filter_g = g;
            prev.filter_b = b;
            prev.fade_param = Tween::constant(100.0);
            prev
        } else {
            StandState {
                slot,
                plane_id: self.cur_plane,
                stand_no,
                char_no: def.char_no,
                spm_file: def.spm_file,
                anim_no: def.anim_no,
                pat_no: def.pat_no,
                base_x: bx,
                base_y: by + self.db.stand_add_y as f32,
                zoom_x: Tween::constant(zoom),
                zoom_y: Tween::constant(zoom),
                filter,
                filter_r: r,
                filter_g: g,
                filter_b: b,
                ..Default::default()
            }
        };
        let (dur, _) = decode_nexas_time(time);
        if dur > 0.0 && !self.fast_forward_waits && (is_brand_new || move_dir != 0 || st.fade_param.value() < 99.0) {
            st.fade_param = Tween::constant(0.0);
            st.fade_param.start_to(100.0, time);
        }
        if dur > 0.0 && !self.fast_forward_waits {
            let slide = (self.db.screen_width as f32 * 0.065).clamp(64.0, 140.0);
            let (sx, sy) = match move_dir {
                1 => (slide, 0.0),      // MOVE_LEFT (moves leftwards into slot from right)
                2 => (-slide, 0.0),     // MOVE_RIGHT (moves rightwards into slot from left)
                3 => (0.0, slide),      // MOVE_UP (moves upwards into slot from below)
                4 => (0.0, -slide),     // MOVE_DOWN (moves downwards into slot from above)
                5 => (slide, slide),    // MOVE_LEFTUP
                6 => (-slide, slide),   // MOVE_RIGHTUP
                7 => (slide, -slide),   // MOVE_LEFTDOWN
                8 => (-slide, -slide),  // MOVE_RIGHTDOWN
                _ => (0.0, 0.0),
            };
            if sx != 0.0 {
                st.move_x = Tween::constant(sx);
                st.move_x.start_to(0.0, time);
            }
            if sy != 0.0 {
                st.move_y = Tween::constant(sy);
                st.move_y.start_to(0.0, time);
            }
            if no_wait == 0 && (st.fade_param.is_active() || st.move_x.is_active() || st.move_y.is_active()) {
                self.wait_stand_pos = slot;
            }
        }
        self.stands.insert(pk(self.cur_plane, slot), st);
    }
}

struct NullMetrics;
impl AssetMetrics for NullMetrics {
    fn image_size(&mut self, _: &str) -> (i32, i32) {
        (0, 0)
    }
    fn image_alpha_at(&mut self, _: &str, _: i32, _: i32) -> u8 {
        255
    }
    fn spm_bounds(&mut self, _: &str, _: i32, _: i32) -> SpmBounds {
        SpmBounds::default()
    }
    fn spm_layer_rects(&mut self, _: &str, _: i32, _: i32) -> Vec<SpmBounds> {
        Vec::new()
    }
    fn spm_anim_count(&mut self, _: &str) -> i32 {
        0
    }
    fn spm_anim_finished(&mut self, _: &str, _: i32, _: i64) -> bool {
        true
    }
}

/// Simple standalone SPM + Image bounds cache usable with or without GPU.
pub struct CpuAssetMetrics {
    vfs: Arc<NexasVfs>,
    img_sizes: HashMap<String, (i32, i32)>,
    spms: HashMap<String, SpmModel>,
}

impl CpuAssetMetrics {
    pub fn new(vfs: Arc<NexasVfs>) -> Self {
        Self {
            vfs,
            img_sizes: HashMap::new(),
            spms: HashMap::new(),
        }
    }

    pub fn get_spm(&mut self, name: &str) -> Option<&SpmModel> {
        let key = to_lower_ascii(strip_path(name));
        if !self.spms.contains_key(&key) {
            if let Some(nb) = self.vfs.read_spm(name) {
                if let Ok(m) = SpmModel::parse(&nb.data, self.vfs.encoding()) {
                    self.spms.insert(key.clone(), m);
                }
            }
        }
        self.spms.get(&key)
    }
}

impl AssetMetrics for CpuAssetMetrics {
    fn image_size(&mut self, name: &str) -> (i32, i32) {
        let key = to_lower_ascii(strip_path(name));
        if let Some(&sz) = self.img_sizes.get(&key) {
            return sz;
        }
        let sz = self
            .vfs
            .read_image(name)
            .and_then(|nb| image::load_from_memory(&nb.data).ok())
            .map(|im| (im.width() as i32, im.height() as i32))
            .unwrap_or((0, 0));
        self.img_sizes.insert(key, sz);
        sz
    }

    fn image_alpha_at(&mut self, _name: &str, _x: i32, _y: i32) -> u8 {
        255
    }

    fn spm_bounds(&mut self, spm_name: &str, anim_no: i32, pat_override: i32) -> SpmBounds {
        self.get_spm(spm_name)
            .map(|m| m.get_bounds(anim_no, pat_override))
            .unwrap_or_default()
    }

    fn spm_layer_rects(&mut self, spm_name: &str, anim_no: i32, pat_override: i32) -> Vec<SpmBounds> {
        self.get_spm(spm_name)
            .map(|m| m.get_layer_rects(anim_no, pat_override))
            .unwrap_or_default()
    }

    fn spm_anim_count(&mut self, spm_name: &str) -> i32 {
        self.get_spm(spm_name)
            .map(|m| m.anims.len() as i32)
            .unwrap_or(0)
    }

    fn spm_anim_finished(&mut self, spm_name: &str, anim_no: i32, elapsed_ms: i64) -> bool {
        self.get_spm(spm_name)
            .map(|m| m.is_animation_finished(anim_no, elapsed_ms))
            .unwrap_or(true)
    }
}

/// C `atoi` / `strtol` style integer parser for VM opcode 68 (`StrToInt`).
fn parse_c_int(s: &str) -> i32 {
    let t = s.trim_start();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        return i32::from_str_radix(&digits, 16).unwrap_or(0);
    }
    let mut end = 0usize;
    let bytes = t.as_bytes();
    if !bytes.is_empty() && (bytes[0] == b'-' || bytes[0] == b'+') {
        end = 1;
    }
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    t[..end].parse::<i32>().unwrap_or(0)
}

/// Extract pixel height from NeXAS `.fnt` resource names such as
/// `"源真ゴシック等幅Normal_30x30.fnt"`, `"system24b.fnt"`, `"systemascii16.fnt"`.
fn parse_fnt_size_px(font_spec: &str) -> Option<i32> {
    let low = font_spec.trim().to_ascii_lowercase();
    if low.is_empty() {
        return None;
    }
    let stem = low.strip_suffix(".fnt").unwrap_or(&low);
    // 1. Pattern `_WxH` (e.g. `_30x30` -> 30)
    if let Some(pos) = stem.rfind('x') {
        let h_str: String = stem[pos + 1..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(h) = h_str.parse::<i32>() {
            if (8..=128).contains(&h) {
                return Some(h);
            }
        }
    }
    // 2. Trailing digits before optional `b` (e.g. `system24b` -> 24, `system32` -> 32)
    let trimmed = stem.trim_end_matches('b');
    let digits_rev: String = trimmed
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if !digits_rev.is_empty() {
        let digits: String = digits_rev.chars().rev().collect();
        if let Ok(h) = digits.parse::<i32>() {
            if (8..=128).contains(&h) {
                return Some(h);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexas_assets::TextEncoding;

    fn dummy_vm() -> NexasVm {
        let dir = std::env::temp_dir().join("nexegs_vm_unit_dummy");
        let _ = std::fs::create_dir_all(&dir);
        let vfs = Arc::new(NexasVfs::open(&dir, TextEncoding::Auto).expect("open empty VFS"));
        let db = Arc::new(GameDatabase::load_all(&vfs));
        let audio = Arc::new(Mutex::new(AudioMixer::default()));
        let saves = SaveManager::new(dir.join("saves"));
        NexasVm::new(vfs, db, audio, saves)
    }

    #[test]
    fn test_vm_opcodes_bitwise_shift_dynamic_assign_strconv_and_clamps() {
        let mut vm = dummy_vm();
        let mut m = NullMetrics;
        let strs = vec!["-42px".to_owned(), "0x1A".to_owned()];

        // op 19 BitXor: 0b1100 ^ 0b1010 = 0b0110 (6)
        vm.execute_op_with_strs(0, 0b1100, false, &strs, &mut m);
        vm.execute_op_with_strs(4, 0, false, &strs, &mut m);
        vm.execute_op_with_strs(0, 0b1010, false, &strs, &mut m);
        vm.execute_op_with_strs(6, 1, false, &strs, &mut m);
        vm.execute_op_with_strs(19, 0, false, &strs, &mut m);
        assert_eq!(vm.val_int, 6);

        // op 20 BitNot: ~6 = -7
        vm.execute_op_with_strs(20, 0, false, &strs, &mut m);
        assert_eq!(vm.val_int, !6);

        // op 46 Shl: 3 << 4 = 48
        vm.execute_op_with_strs(0, 3, false, &strs, &mut m);
        vm.execute_op_with_strs(4, 0, false, &strs, &mut m);
        vm.execute_op_with_strs(0, 4, false, &strs, &mut m);
        vm.execute_op_with_strs(6, 1, false, &strs, &mut m);
        vm.execute_op_with_strs(46, 0, false, &strs, &mut m);
        assert_eq!(vm.val_int, 48);

        // op 45 Shr (arithmetic): (-16) >> 2 = -4
        vm.execute_op_with_strs(0, -16, false, &strs, &mut m);
        vm.execute_op_with_strs(4, 0, false, &strs, &mut m);
        vm.execute_op_with_strs(0, 2, false, &strs, &mut m);
        vm.execute_op_with_strs(6, 1, false, &strs, &mut m);
        vm.execute_op_with_strs(45, 0, false, &strs, &mut m);
        assert_eq!(vm.val_int, -4);

        // op 47 ShrUnsigned (logical): (-16u32) >> 2 = 0x3FFFFFFC
        vm.execute_op_with_strs(0, -16, false, &strs, &mut m);
        vm.execute_op_with_strs(4, 0, false, &strs, &mut m);
        vm.execute_op_with_strs(0, 2, false, &strs, &mut m);
        vm.execute_op_with_strs(6, 1, false, &strs, &mut m);
        vm.execute_op_with_strs(47, 0, false, &strs, &mut m);
        assert_eq!(vm.val_int, ((-16i32 as u32) >> 2) as i32);

        // op 48 AddAssign with dynamic index (arg == -1): local[2] = 10; local[2] += 7 -> 17
        vm.cur_ints = vec![0, 0, 10];
        vm.execute_op_with_strs(0, 7, false, &strs, &mut m); // rhs = 7
        vm.execute_op_with_strs(4, 0, false, &strs, &mut m); // push rhs
        vm.execute_op_with_strs(0, 2, false, &strs, &mut m); // val = index 2
        vm.execute_op_with_strs(6, 1, false, &strs, &mut m); // tmp = rhs 7
        vm.execute_op_with_strs(48, -1, false, &strs, &mut m);
        assert_eq!(vm.cur_ints[2], 17);

        // op 63 IntToStr (arg == 0 and arg == 1)
        vm.val_int = 1234;
        vm.val_is_str = false;
        vm.execute_op_with_strs(63, 0, false, &strs, &mut m);
        assert!(vm.val_is_str && vm.val_str == "1234");
        vm.tmp_int = -99;
        vm.tmp_is_str = false;
        vm.execute_op_with_strs(63, 1, false, &strs, &mut m);
        assert!(vm.tmp_is_str && vm.tmp_str == "-99");

        // op 68 StrToInt (decimal & hex prefix)
        vm.val_str = "-42px".to_owned();
        vm.val_is_str = true;
        vm.execute_op_with_strs(68, 0, false, &strs, &mut m);
        assert!(!vm.val_is_str && vm.val_int == -42);
        vm.tmp_str = "0x1A".to_owned();
        vm.tmp_is_str = true;
        vm.execute_op_with_strs(68, 1, false, &strs, &mut m);
        assert!(!vm.tmp_is_str && vm.tmp_int == 26);

        // op 71/72/73 clamps & relative flag keyed by param_stack.len() after op 5
        vm.param_stack.clear();
        vm.param_min_clamps.clear();
        vm.param_max_clamps.clear();
        vm.param_is_relative.clear();
        vm.val_int = 250;
        vm.val_is_str = false;
        vm.execute_op_with_strs(5, 0, false, &strs, &mut m); // push arg -> len=1
        vm.val_int = 0;
        vm.execute_op_with_strs(71, 0, false, &strs, &mut m); // min=0 for p_key=1
        vm.val_int = 100;
        vm.execute_op_with_strs(72, 0, false, &strs, &mut m); // max=100 for p_key=1
        vm.execute_op_with_strs(73, 0, false, &strs, &mut m); // relative flag for p_key=1
        assert_eq!(vm.param_min_clamps.get(&1), Some(&0));
        assert_eq!(vm.param_max_clamps.get(&1), Some(&100));
        assert_eq!(vm.param_is_relative.get(&1), Some(&true));
    }

    #[test]
    fn test_add_message_preserves_reveal_backlog_and_voice() {
        let mut vm = dummy_vm();
        vm.persistent.config.text_speed = 16; // non-instant reveal
        vm.message.window_open = true;
        vm.set_message(0, -1, "Hina".to_owned(), "@v1001「Hello@e".to_owned(), false);
        assert_eq!(vm.message.parsed.text, "「Hello");
        assert_eq!(vm.message.parsed.voice_id, "1001");
        assert!(vm.message.parsed.auto_advance_on_end);
        assert_eq!(vm.backlog.len(), 1);
        vm.message.revealed_chars = 6.0;

        // Append second fragment without @v -> must NOT reset revealed_chars, duplicate backlog, or clear voice_id
        vm.append_message(" world!」".to_owned());
        assert_eq!(vm.message.parsed.text, "「Hello world!」");
        assert_eq!(vm.message.parsed.voice_id, "1001");
        assert_eq!(vm.message.revealed_chars, 6.0, "AddMessage must preserve already-revealed chars");
        assert_eq!(vm.backlog.len(), 1, "AddMessage must update last BackLog entry in-place");
        assert_eq!(vm.backlog[0].text, "「Hello world!」");
        assert!(!vm.message.parsed.auto_advance_on_end, "appended fragment without @e clears @e");
    }

    #[test]
    fn test_per_plane_isolation_moveplane_zoomcycle_and_relative_motion() {
        let mut vm = dummy_vm();
        let mut m = NullMetrics;
        let sv = |i: i32| StackVal { int_val: i, str_val: String::new(), is_str: false, is_relative: false };
        let sv_rel = |i: i32| StackVal { int_val: i, str_val: String::new(), is_str: false, is_relative: true };
        let ss = |s: &str| StackVal { int_val: 0, str_val: s.to_owned(), is_str: true, is_relative: false };

        // Plane 0: Object 1000 border + Scroll(-50, 0)
        vm.invoke_builtin(FuncId::SetPlane, &[sv(0)], &mut m);
        vm.invoke_builtin(FuncId::SetObject, &[sv(1000), ss("border.png"), sv(0), sv(0), sv(0x0801)], &mut m);
        vm.invoke_builtin(FuncId::Scroll, &[sv(0), sv(-50), sv(0), sv(0)], &mut m);

        // Plane 1: MovePlane(+425, -30) -> SetVisual -> Object 1000 mask -> Scroll(-800, 80)
        vm.invoke_builtin(FuncId::SetPlane, &[sv(1)], &mut m);
        vm.invoke_builtin(FuncId::MovePlane, &[sv(0), sv(425), sv(-30), sv(0)], &mut m);
        vm.invoke_builtin(FuncId::SetVisual, &[sv(0)], &mut m);
        vm.invoke_builtin(FuncId::SetObject, &[sv(1000), ss("mask.png"), sv(0), sv(0), sv(0x2800)], &mut m);
        vm.invoke_builtin(FuncId::Scroll, &[sv(0), sv(-800), sv(80), sv(0)], &mut m);

        // Plane 0 border & scroll MUST remain intact; Plane 1 MovePlane MUST survive SetVisual!
        assert!(vm.objects.contains_key(&pk(0, 1000)));
        assert!(vm.objects.contains_key(&pk(1, 1000)));
        assert!((vm.planes[&0].scroll_x.value() - (-50.0)).abs() < 0.01);
        assert!((vm.planes[&1].scroll_x.value() - (-800.0)).abs() < 0.01);
        assert!((vm.planes[&1].plane_x.value() - 425.0).abs() < 0.01);
        assert!((vm.planes[&1].plane_y.value() - (-30.0)).abs() < 0.01);

        // ZoomCycleObject arg order: (id, time, sx0=75, sy0=85, sx1=100, sy1=100)
        vm.invoke_builtin(FuncId::ZoomCycleObject, &[sv(1000), sv(40), sv(75), sv(85), sv(100), sv(100)], &mut m);
        let o1 = &vm.objects[&pk(1, 1000)];
        assert!((o1.zoom_cycle_x.start_val - 75.0).abs() < 0.01);
        assert!((o1.zoom_cycle_x.end_val - 100.0).abs() < 0.01);
        assert!((o1.zoom_cycle_y.start_val - 85.0).abs() < 0.01);
        assert!((o1.zoom_cycle_y.end_val - 100.0).abs() < 0.01);

        // Relative @ motion with task chaining on Plane 1 Object 1000: 0 -> @+20 -> @-20
        vm.invoke_builtin(FuncId::MoveObject, &[sv(1000), sv(10), sv_rel(0), sv_rel(20), sv(1), sv(0)], &mut m);
        vm.invoke_builtin(FuncId::MoveObject, &[sv(1000), sv(10), sv_rel(0), sv_rel(-20), sv(1), sv(0)], &mut m);
        assert!((vm.objects[&pk(1, 1000)].y.final_target() - 0.0).abs() < 0.01);
        assert_eq!(vm.objects[&pk(1, 1000)].y.queue.len(), 1);

        // DelPlane(1) deletes ONLY Plane 1 objects, keeping Plane 0 intact
        vm.invoke_builtin(FuncId::DelPlane, &[sv(1)], &mut m);
        assert!(vm.objects.contains_key(&pk(0, 1000)));
        assert!(!vm.objects.contains_key(&pk(1, 1000)));
    }
}
