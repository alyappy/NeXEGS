use std::collections::HashMap;

use crate::dat_table::DatTable;
use crate::encoding::{strip_path, to_lower_ascii};
use crate::spm::SpmModel;
use crate::vfs::NexasVfs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiSpmKind {
    MessageWindow,
    MessageIcon,
    ControlBar,
    SystemBar,
    SelectMenu,
    BackLog,
    Save,
    CheckWindow,
    TabBar,
    TitleBar,
    ScrollBar,
    Config,
    HelpChip,
    TimeGauge,
    MessageBox,
    Slider,
    NewIcon,
    ExtraMode,
    ExtraModeBar,
    ExtraModeButton,
    ExtraModeControlBar,
    ExtraModeTabButton,
    ExtraModeTabSelectButton,
    ExtraModeCg,
    SoundBar,
    BgmName,
    PlayBgmName,
    KeyboardButton,
    Command,
    QuickConfigBar,
    AutoModeBar,
    SkipModeBar,
    ConstaIcon,
    ConstagramMenu,
    MouseCursor,
    PlayerName,
}

#[derive(Debug, Clone, Copy)]
pub struct FontSpec {
    pub width: i32,
    pub height: i32,
    pub char_spacing: i32,
    pub line_spacing: i32,
    pub grad_type: i32,
    pub bold: i32,
    pub outline: i32,
    pub shadow: i32,
    pub outline_r: u8,
    pub outline_g: u8,
    pub outline_b: u8,
}

impl Default for FontSpec {
    fn default() -> Self {
        Self {
            width: 32,
            height: 34,
            char_spacing: 1,
            line_spacing: 14,
            grad_type: -1,
            bold: -1,
            outline: -1,
            shadow: -1,
            outline_r: 0,
            outline_g: 0,
            outline_b: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UiButtonDef {
    pub x: i32,
    pub y: i32,
    pub slider_width: i32,
    pub anim_normal: i32,
    pub anim_off: i32,
    pub anim_cursor: i32,
    pub help: String,
}

#[derive(Debug, Clone, Default)]
pub struct UiButtonExDef {
    pub btn_type: i32,
    pub config_tab: i32,
    pub sys_flg: i32,
    pub flg_val: i32,
    pub default_val: i32,
    pub x: i32,
    pub y: i32,
    pub slider_width: i32,
    pub anim_normal: i32,
    pub anim_off: i32,
    pub anim_cursor: i32,
    pub help: String,
}

#[derive(Debug, Clone, Default)]
pub struct UiButtonLangDef {
    pub btn_type: i32,
    pub config_tab: i32,
    pub slt_type: i32,
    pub lang_id: i32,
    pub x: i32,
    pub y: i32,
    pub slider_width: i32,
    pub anim_normal: i32,
    pub anim_off: i32,
    pub anim_cursor: i32,
    pub help: String,
}

#[derive(Debug, Clone, Default)]
pub struct AdvSampleConfig {
    pub win_type: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub prio_fix: bool,
    pub bg_visual_no: i32,
    pub stands: [(i32, i32); 4], // (stand_no, stand_pos)
    pub speaker: String,
    pub message: String,
    pub sample_messages: [String; 5],
}

#[derive(Debug, Clone, Default)]
pub struct ConfigStringPos {
    pub config_tab: i32,
    pub x: i32,
    pub y: i32,
    pub align: i32,
}

#[derive(Debug, Clone)]
pub struct ExtraModeConfig {
    pub cg_bg_vis: i32,
    pub music_bg_vis: i32,
    pub replay_bg_vis: i32,
    pub event_bg_vis: i32,
    pub cg_tab_count: i32,
    pub replay_tab_count: i32,
    pub event_tab_count: i32,
    pub cg_thumb_anim: i32,
    pub cg_frame_anim: i32,
    pub replay_thumb_anim: i32,
    pub replay_frame_anim: i32,
    pub music_btn_anim: i32,
    pub event_btn_anim: i32,
    pub chara_left_arrow_anim: i32,
    pub chara_right_arrow_anim: i32,
    pub show_total_rate: bool,
    pub show_char_rate: bool,
    pub total_rate_anim: i32,
    pub total_rate_x: i32,
    pub total_rate_h: i32,
    pub cg_tab_frame_anim: i32,
    pub cg_tab_frame_y: i32,
    pub cg_tab_btn_rel_y: i32,
    pub cg_tab_btn_h: i32,
    pub cg_rate_rel_x: i32,
    pub cg_rate_rel_y: i32,
    pub cg_thumb_prefix: String,
    pub cg_cols: i32,
    pub cg_rows: i32,
    pub cg_start_x: i32,
    pub cg_start_y: i32,
    pub cg_step_x: i32,
    pub cg_step_y: i32,
    pub music_cols: i32,
    pub music_rows: i32,
    pub music_start_x: i32,
    pub music_start_y: i32,
    pub music_step_x: i32,
    pub music_step_y: i32,
    pub replay_tab_frame_y: i32,
    pub replay_tab_btn_rel_y: i32,
    pub replay_tab_btn_h: i32,
    pub replay_thumb_prefix: String,
    pub replay_cols: i32,
    pub replay_rows: i32,
    pub replay_start_x: i32,
    pub replay_start_y: i32,
    pub replay_step_x: i32,
    pub replay_step_y: i32,
}

impl Default for ExtraModeConfig {
    fn default() -> Self {
        Self {
            cg_bg_vis: -1,
            music_bg_vis: -1,
            replay_bg_vis: -1,
            event_bg_vis: -1,
            cg_tab_count: 4,
            replay_tab_count: 0,
            event_tab_count: 0,
            cg_thumb_anim: 0,
            cg_frame_anim: 1,
            replay_thumb_anim: 2,
            replay_frame_anim: 3,
            music_btn_anim: 4,
            event_btn_anim: 5,
            chara_left_arrow_anim: 6,
            chara_right_arrow_anim: 7,
            show_total_rate: false,
            show_char_rate: false,
            total_rate_anim: -1,
            total_rate_x: 400,
            total_rate_h: 70,
            cg_tab_frame_anim: 0,
            cg_tab_frame_y: 118,
            cg_tab_btn_rel_y: 0,
            cg_tab_btn_h: 150,
            cg_rate_rel_x: 25,
            cg_rate_rel_y: 40,
            cg_thumb_prefix: "T_".into(),
            cg_cols: 3,
            cg_rows: 3,
            cg_start_x: 495,
            cg_start_y: 125,
            cg_step_x: 448,
            cg_step_y: 266,
            music_cols: 2,
            music_rows: 8,
            music_start_x: 60,
            music_start_y: 130,
            music_step_x: 879,
            music_step_y: 108,
            replay_tab_frame_y: 0,
            replay_tab_btn_rel_y: 80,
            replay_tab_btn_h: 140,
            replay_thumb_prefix: "T_".into(),
            replay_cols: 3,
            replay_rows: 3,
            replay_start_x: 495,
            replay_start_y: 125,
            replay_step_x: 448,
            replay_step_y: 266,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NativePlayerNameConfig {
    pub enabled: bool,
    pub defaults: [String; 3],
    pub max_lens: [usize; 3],
    pub frame_pos: (i32, i32),
    pub btn_pos: [(i32, i32); 3],
    pub text_rel: [(i32, i32); 3],
    pub btn_default_pos: (i32, i32),
    pub btn_ok_pos: (i32, i32),
    pub btn_title_pos: (i32, i32),
    pub has_seiza_dropdown: bool,
}

impl Default for NativePlayerNameConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            defaults: Default::default(),
            max_lens: [8, 8, 16],
            frame_pos: (0, 0),
            btn_pos: [(-1, -1); 3],
            text_rel: [(0, 0); 3],
            btn_default_pos: (-1, -1),
            btn_ok_pos: (-1, -1),
            btn_title_pos: (-1, -1),
            has_seiza_dropdown: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NativeUiConfig {
    pub uses_split_ui_spms: bool,
    pub interface_spm_file: String,
    pub extra_mode_spm_file: String,
    pub mouse_cursor_spm_file: String,
    pub mouse_cursor_anim_no: i32,

    pub default_window_alpha: i32,
    pub default_face_show_mode: i32,
    pub default_msg_speed: i32,
    pub default_font_family: String,
    pub default_font_grad: i32,
    pub default_font_bold: i32,
    pub default_font_outline: i32,
    pub default_font_shadow: i32,

    pub face_prefix: String,
    pub kinsoku: bool,
    pub auto_indent: bool,
    pub novel_lead_space: bool,
    pub show_name_in_simple: bool,

    pub normal_win_anim: [[i32; 2]; 4],
    pub simple_win_anim: [[i32; 2]; 4],
    pub novel_win_anim: [[i32; 2]; 4],
    pub msg_line_anim: i32,

    pub msg_win_x: i32,
    pub msg_win_y: i32,
    pub novel_win_x: i32,
    pub novel_win_y: i32,
    pub msg_text_x: i32,
    pub msg_text_y: i32,
    pub novel_text_x: i32,
    pub novel_text_y: i32,
    pub msg_text_width: i32,
    pub novel_text_width: i32,
    pub ruby_top_margin: i32,
    pub novel_msg_margin: i32,

    pub wait_icon_normal_anim: i32,
    pub wait_icon_read_anim: i32,
    pub wait_icon_enter_anim: i32,
    pub wait_icon_x: i32,
    pub wait_icon_y: i32,
    pub already_mark_anim: i32,
    pub already_mark_x: i32,
    pub already_mark_y: i32,
    pub novel_next_icon_anim: i32,
    pub novel_page_icon_anim: i32,

    pub face_frame_anim: i32,
    pub face_x: i32,
    pub face_y: i32,

    pub name_prefix: String,
    pub name_suffix: String,
    pub name_win_normal_body: i32,
    pub name_win_normal_frame: i32,
    pub name_win_simple_body: i32,
    pub name_win_simple_frame: i32,
    pub name_win_priority: i32,
    pub name_win_x: i32,
    pub name_win_y: i32,
    pub name_win_no_face_x: i32,
    pub name_win_no_face_y: i32,
    pub name_align: i32,
    pub name_align_no_face: i32,
    pub name_text_x: i32,
    pub name_text_y: i32,
    pub name_text_no_face_x: i32,
    pub name_text_no_face_y: i32,

    pub check_win_anims: [i32; 18],
    pub check_win_count: usize,
    pub check_win_return_title_anim: i32,
    pub check_win_exit_anim: i32,
    pub check_win_x: i32,
    pub check_win_y: i32,
    pub msg_box_anim: i32,
    pub msg_box_x: i32,
    pub msg_box_y: i32,

    pub backlog_prefix: String,
    pub backlog_suffix: String,
    pub backlog_voice_anims: [i32; 3],
    pub backlog_voice_cursor_anims: [i32; 3],
    pub backlog_text_anims: [i32; 3],
    pub backlog_text_cursor_anims: [i32; 3],
    pub backlog_voice_icon_anim: i32,
    pub backlog_face_frame_anim: i32,
    pub backlog_voice_x: i32,
    pub backlog_voice_icon_x: i32,
    pub backlog_voice_icon_y: i32,
    pub backlog_face_x: i32,
    pub backlog_face_y: i32,
    pub backlog_text_x: i32,
    pub backlog_msg_x: i32,
    pub backlog_margin_y: i32,

    pub bar_width: i32,
    pub scroll_bar_bg_anim: i32,
    pub scroll_bar_top_anim: i32,
    pub scroll_bar_mid_anim: i32,
    pub scroll_bar_bot_anim: i32,
    pub control_bar_anim: i32,
    pub control_bar_x: i32,
    pub control_bar_init_locked: bool,
    pub system_bar_anim: i32,
    pub system_bar_x: i32,
    pub auto_mode_bar_anim: i32,
    pub auto_mode_bar_x: i32,
    pub skip_mode_bar_anim: i32,
    pub skip_mode_bar_x: i32,
    pub quick_config_anim: i32,
    pub extra_mode_bar_anim: i32,
    pub extra_mode_bar_x: i32,
    pub extra_mode_ctrl_bar_anim: i32,
    pub extra_mode_ctrl_bar_x: i32,
    pub sound_bar_anim: i32,
    pub sound_bar_gauge_anim: i32,
    pub sound_bar_x: i32,
    pub sound_bar_bgm_x: i32,
    pub sound_bar_bgm_y: i32,
    pub sound_bar_time_anims: [i32; 12],
    pub sound_bar_time_x: i32,
    pub sound_bar_time_y: i32,
    pub sound_bar_time_spacing: i32,
    pub sound_bar_slash_spacing: i32,
    pub voice_tab_bar_anim: i32,
    pub voice_tab_x: i32,
    pub voice_tab_y: i32,
    pub font_color_list_anims: [i32; 3],
    pub tab_bar_save_anim: i32,
    pub tab_bar_config_anim: i32,
    pub tab_bar_y: i32,

    pub save_slot_w: i32,
    pub save_slot_h: i32,
    pub save_slot_normal_anim: i32,
    pub save_slot_mark_anim: i32,
    pub save_num_normal_anims: [i32; 10],
    pub save_no_data_anim: i32,
    pub save_thumb_frame_anim: i32,
    pub save_slot_count: i32,
    pub save_num_x1: i32,
    pub save_num_x10: i32,
    pub save_num_x1_2: i32,
    pub save_thumb_x: i32,
    pub save_thumb_y: i32,
    pub save_thumb_w: i32,
    pub save_thumb_h: i32,
    pub save_event_x: i32,
    pub save_event_y: i32,
    pub save_show_event_name: bool,
    pub save_player_x: i32,
    pub save_player_y: i32,
    pub save_msg_x: i32,
    pub save_msg_y: i32,
    pub save_msg_lines: i32,
    pub save_time_x: i32,
    pub save_time_y: i32,

    pub select_left_anim: i32,
    pub select_center_anim: i32,
    pub select_right_anim: i32,
    pub select_sel_left_anim: i32,
    pub select_sel_center_anim: i32,
    pub select_sel_right_anim: i32,
    pub select_min_width: i32,
    pub select_step_y: i32,
    pub help_chip_anims: [i32; 9],
    pub config_menu_anims: [i32; 9],
    pub title_bar_anims: [i32; 8],
    pub adv_sample: AdvSampleConfig,
    pub extra_mode: ExtraModeConfig,
    pub player_name: NativePlayerNameConfig,
    pub config_strings: Vec<ConfigStringPos>,

    pub msg_fonts: [FontSpec; 6],
    pub ruby_font: FontSpec,
    pub name_font: FontSpec,
    pub choice_font: FontSpec,
    pub help_font: FontSpec,
    pub info_msg_font: FontSpec,
    pub bgm_title_font: FontSpec,
    pub save_msg_font: FontSpec,
    pub save_time_font: FontSpec,

    pub select_seen_color: u32,
    pub select_unseen_color: u32,
    pub help_chip_color: u32,
    pub save_comment_color: u32,
    pub save_time_color: u32,
    pub no_data_color: u32,
    pub info_msg_color: u32,
    pub info_msg_special_color: u32,
    pub info_msg_error_color: u32,
    pub info_msg_frame_color: u32,
    pub bgm_title_color: u32,

    /// All categories parsed from `button.dat` / `button.datu8`
    pub button_categories: Vec<Vec<UiButtonDef>>,
    /// Normalized 21 Config sections matching Config/button.txt order for BOTH categorized & flat button.dat
    pub config_sections: Vec<Vec<UiButtonDef>>,
    /// Extra config buttons from `buttonex.dat` / `buttonex.datu8`
    pub button_ex: Vec<UiButtonExDef>,
    /// Native UI language buttons from `buttonlanguage.dat` (`Config/buttonlanguage.def`)
    pub button_language: Vec<UiButtonLangDef>,
    pub scroll_bar_buttons: Vec<UiButtonDef>,
    pub control_bar_buttons: Vec<UiButtonDef>,
    pub save_bar_buttons: Vec<UiButtonDef>,
    pub save_slot_buttons: Vec<UiButtonDef>,
    pub system_bar_buttons: Vec<UiButtonDef>,
    pub tab_bar_buttons: Vec<UiButtonDef>,
    pub extra_mode_bar_buttons: Vec<UiButtonDef>,
    pub extra_mode_ctrl_buttons: Vec<UiButtonDef>,
    pub sound_bar_buttons: Vec<UiButtonDef>,
    pub voice_tab_buttons: Vec<UiButtonDef>,
    pub system_voice_buttons: Vec<UiButtonDef>,
    pub command_list_buttons: Vec<UiButtonDef>,
    pub command_anim_base: i32,
    pub mouse_assign_buttons: Vec<UiButtonDef>,
    pub check_window_buttons: Vec<UiButtonDef>,
    pub config_adv_alpha_slider: Option<UiButtonDef>,
    pub config_msg_speed_slider: Option<UiButtonDef>,
    pub config_auto_speed_slider: Option<UiButtonDef>,
    pub config_skip_speed_slider: Option<UiButtonDef>,
    pub config_sound_sliders: [Option<UiButtonDef>; 5],
    pub config_sound_test_btns: [Option<UiButtonDef>; 4],

    pub bundled_fonts: Vec<String>,
    pub font_resources: Vec<(String, String)>,
    pub primary_font_file: String,
    pub menu_wallpapers: Vec<String>,
    pub system_se_files: Vec<String>,

    /// Default input command bindings parsed from `keycommand.dat` and `system.dat`
    /// (`Command.spm` anim indices `1..=29`, `0` = unassigned).
    pub default_keyboard_cmds: Vec<i32>,
    pub default_mouse_cmds: [i32; 8],
    pub default_touch_cmds: [i32; 10],
    pub default_gamepad_cmds: [i32; 15],
    /// Relative PC save folder name from `system.dat` col 12 (e.g. `"ENTERGRAM\\制服カノジョ"`).
    pub save_folder_name: String,
}

impl Default for NativeUiConfig {
    fn default() -> Self {
        Self {
            uses_split_ui_spms: false,
            interface_spm_file: "Interface.spm".into(),
            extra_mode_spm_file: "ExtraMode.spm".into(),
            mouse_cursor_spm_file: String::new(),
            mouse_cursor_anim_no: -1,

            default_window_alpha: 26,
            default_face_show_mode: 1,
            default_msg_speed: 16,
            default_font_family: String::new(),
            default_font_grad: 0,
            default_font_bold: 0,
            default_font_outline: 1,
            default_font_shadow: 1,

            face_prefix: "B".into(),
            kinsoku: true,
            auto_indent: true,
            novel_lead_space: true,
            show_name_in_simple: true,

            normal_win_anim: [[-1; 2]; 4],
            simple_win_anim: [[-1; 2]; 4],
            novel_win_anim: [[-1; 2]; 4],
            msg_line_anim: -1,

            msg_win_x: 0,
            msg_win_y: 810,
            novel_win_x: 0,
            novel_win_y: 0,
            msg_text_x: 360,
            msg_text_y: 40,
            novel_text_x: 120,
            novel_text_y: 60,
            msg_text_width: 1200,
            novel_text_width: 1680,
            ruby_top_margin: 18,
            novel_msg_margin: 12,

            wait_icon_normal_anim: -1,
            wait_icon_read_anim: -1,
            wait_icon_enter_anim: -1,
            wait_icon_x: 0,
            wait_icon_y: 0,
            already_mark_anim: -1,
            already_mark_x: 0,
            already_mark_y: 0,
            novel_next_icon_anim: -1,
            novel_page_icon_anim: -1,

            face_frame_anim: -1,
            face_x: -1,
            face_y: 0,

            name_prefix: String::new(),
            name_suffix: String::new(),
            name_win_normal_body: -1,
            name_win_normal_frame: -1,
            name_win_simple_body: -1,
            name_win_simple_frame: -1,
            name_win_priority: 1,
            name_win_x: 360,
            name_win_y: 770,
            name_win_no_face_x: 360,
            name_win_no_face_y: 770,
            name_align: 0,
            name_align_no_face: 0,
            name_text_x: 20,
            name_text_y: 0,
            name_text_no_face_x: 20,
            name_text_no_face_y: 0,

            check_win_anims: [-1; 18],
            check_win_count: 0,
            check_win_return_title_anim: -1,
            check_win_exit_anim: -1,
            check_win_x: 960,
            check_win_y: 540,
            msg_box_anim: -1,
            msg_box_x: 480,
            msg_box_y: 360,

            backlog_prefix: "【".into(),
            backlog_suffix: "】".into(),
            backlog_voice_anims: [-1; 3],
            backlog_voice_cursor_anims: [-1; 3],
            backlog_text_anims: [-1; 3],
            backlog_text_cursor_anims: [-1; 3],
            backlog_voice_icon_anim: -1,
            backlog_face_frame_anim: -1,
            backlog_voice_x: 120,
            backlog_voice_icon_x: 40,
            backlog_voice_icon_y: -1,
            backlog_face_x: 160,
            backlog_face_y: -1,
            backlog_text_x: 340,
            backlog_msg_x: 20,
            backlog_margin_y: 12,

            bar_width: 45,
            scroll_bar_bg_anim: -1,
            scroll_bar_top_anim: -1,
            scroll_bar_mid_anim: -1,
            scroll_bar_bot_anim: -1,
            control_bar_anim: -1,
            control_bar_x: 0,
            control_bar_init_locked: true,
            system_bar_anim: -1,
            system_bar_x: 0,
            auto_mode_bar_anim: -1,
            auto_mode_bar_x: 0,
            skip_mode_bar_anim: -1,
            skip_mode_bar_x: 0,
            quick_config_anim: -1,
            extra_mode_bar_anim: -1,
            extra_mode_bar_x: 0,
            extra_mode_ctrl_bar_anim: -1,
            extra_mode_ctrl_bar_x: 0,
            sound_bar_anim: -1,
            sound_bar_gauge_anim: -1,
            sound_bar_x: 827,
            sound_bar_bgm_x: 25,
            sound_bar_bgm_y: 14,
            sound_bar_time_anims: [-1; 12],
            sound_bar_time_x: 570,
            sound_bar_time_y: 23,
            sound_bar_time_spacing: 12,
            sound_bar_slash_spacing: 12,
            voice_tab_bar_anim: -1,
            voice_tab_x: 267,
            voice_tab_y: 446,
            font_color_list_anims: [-1; 3],
            tab_bar_save_anim: -1,
            tab_bar_config_anim: -1,
            tab_bar_y: 40,

            save_slot_w: 420,
            save_slot_h: 150,
            save_slot_normal_anim: -1,
            save_slot_mark_anim: -1,
            save_num_normal_anims: [-1; 10],
            save_no_data_anim: -1,
            save_thumb_frame_anim: -1,
            save_slot_count: 12,
            save_num_x1: 24,
            save_num_x10: 20,
            save_num_x1_2: 36,
            save_thumb_x: 16,
            save_thumb_y: 40,
            save_thumb_w: 200,
            save_thumb_h: 112,
            save_event_x: 70,
            save_event_y: 4,
            save_show_event_name: false,
            save_player_x: -1,
            save_player_y: -1,
            save_msg_x: 240,
            save_msg_y: 45,
            save_msg_lines: 3,
            save_time_x: 240,
            save_time_y: 130,

            select_left_anim: -1,
            select_center_anim: -1,
            select_right_anim: -1,
            select_sel_left_anim: -1,
            select_sel_center_anim: -1,
            select_sel_right_anim: -1,
            select_min_width: 400,
            select_step_y: 80,
            help_chip_anims: [-1; 9],
            config_menu_anims: [-1; 9],
            title_bar_anims: [-1; 8],
            adv_sample: AdvSampleConfig::default(),
            extra_mode: ExtraModeConfig::default(),
            player_name: NativePlayerNameConfig::default(),
            config_strings: Vec::new(),

            msg_fonts: [FontSpec::default(); 6],
            ruby_font: FontSpec {
                width: 14,
                height: 16,
                ..Default::default()
            },
            name_font: FontSpec::default(),
            choice_font: FontSpec::default(),
            help_font: FontSpec {
                width: 18,
                height: 20,
                ..Default::default()
            },
            info_msg_font: FontSpec {
                width: 24,
                height: 24,
                ..Default::default()
            },
            bgm_title_font: FontSpec {
                width: 22,
                height: 22,
                ..Default::default()
            },
            save_msg_font: FontSpec {
                width: 20,
                height: 22,
                ..Default::default()
            },
            save_time_font: FontSpec {
                width: 18,
                height: 20,
                ..Default::default()
            },

            select_seen_color: 0xFF808080,
            select_unseen_color: 0xFFFFFFFF,
            help_chip_color: 0xFF00DCFF,
            save_comment_color: 0xFFFFFF00,
            save_time_color: 0xFFFFFF00,
            no_data_color: 0xFFF8FB11,
            info_msg_color: 0xFF00FF00,
            info_msg_special_color: 0xFF00FFFF,
            info_msg_error_color: 0xFFFF0000,
            info_msg_frame_color: 0xFF000040,
            bgm_title_color: 0xFF00DCFF,

            button_categories: Vec::new(),
            config_sections: Vec::new(),
            button_ex: Vec::new(),
            button_language: Vec::new(),
            scroll_bar_buttons: Vec::new(),
            control_bar_buttons: Vec::new(),
            save_bar_buttons: Vec::new(),
            save_slot_buttons: Vec::new(),
            system_bar_buttons: Vec::new(),
            tab_bar_buttons: Vec::new(),
            extra_mode_bar_buttons: Vec::new(),
            extra_mode_ctrl_buttons: Vec::new(),
            sound_bar_buttons: Vec::new(),
            voice_tab_buttons: Vec::new(),
            system_voice_buttons: Vec::new(),
            command_list_buttons: Vec::new(),
            command_anim_base: 0,
            mouse_assign_buttons: Vec::new(),
            check_window_buttons: Vec::new(),
            config_adv_alpha_slider: None,
            config_msg_speed_slider: None,
            config_auto_speed_slider: None,
            config_skip_speed_slider: None,
            config_sound_sliders: Default::default(),
            config_sound_test_btns: Default::default(),

            bundled_fonts: Vec::new(),
            font_resources: Vec::new(),
            primary_font_file: String::new(),
            menu_wallpapers: Vec::new(),
            system_se_files: Vec::new(),

            default_keyboard_cmds: Vec::new(),
            default_mouse_cmds: [1, 6, 3, 10, 4, 15, 14, 13],
            default_touch_cmds: [15, 4, 7, 5, 25, 11, 12, 10, 3, 24],
            default_gamepad_cmds: [23, 25, 24, 22, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            save_folder_name: String::new(),
        }
    }
}

fn split_spm_name(kind: UiSpmKind) -> &'static str {
    match kind {
        UiSpmKind::MessageWindow => "MessageWindow.spm",
        UiSpmKind::MessageIcon => "MessageIcon.spm",
        UiSpmKind::ControlBar => "ControlBar.spm",
        UiSpmKind::SystemBar => "SystemBar.spm",
        UiSpmKind::SelectMenu => "SelectMenu.spm",
        UiSpmKind::BackLog => "BackLog.spm",
        UiSpmKind::Save => "Save.spm",
        UiSpmKind::CheckWindow => "CheckWindow.spm",
        UiSpmKind::TabBar => "TabBar.spm",
        UiSpmKind::TitleBar => "TitleBar.spm",
        UiSpmKind::ScrollBar => "ScrollBar.spm",
        UiSpmKind::Config => "Config.spm",
        UiSpmKind::HelpChip => "HelpChip.spm",
        UiSpmKind::TimeGauge => "TimeGauge.spm",
        UiSpmKind::MessageBox => "MessageBox.spm",
        UiSpmKind::Slider => "Slider.spm",
        UiSpmKind::NewIcon => "NewIcon.spm",
        UiSpmKind::ExtraMode => "ExtraMode.spm",
        UiSpmKind::ExtraModeBar => "ExtraModeBar.spm",
        UiSpmKind::ExtraModeButton => "ExtraModeButton.spm",
        UiSpmKind::ExtraModeControlBar => "ExtraModeControlBar.spm",
        UiSpmKind::ExtraModeTabButton => "ExtraModeTabButton.spm",
        UiSpmKind::ExtraModeTabSelectButton => "ExtraModeTabSelectButton.spm",
        UiSpmKind::ExtraModeCg => "ExtraModeCG.spm",
        UiSpmKind::SoundBar => "SoundBar.spm",
        UiSpmKind::BgmName => "BGMName.spm",
        UiSpmKind::PlayBgmName => "PlayBGMName.spm",
        UiSpmKind::KeyboardButton => "KeyboardButton.spm",
        UiSpmKind::Command => "Command.spm",
        UiSpmKind::QuickConfigBar => "QuickConfigBar.spm",
        UiSpmKind::AutoModeBar => "SpeedControlBar.spm",
        UiSpmKind::SkipModeBar => "SpeedControlBar.spm",
        UiSpmKind::ConstaIcon => "ConstaIcon.spm",
        UiSpmKind::ConstagramMenu => "ConstagramMenu.spm",
        UiSpmKind::MouseCursor => "MouseCursor.spm",
        UiSpmKind::PlayerName => "PlayerName.spm",
    }
}

impl NativeUiConfig {
    pub fn resolve_ui_spm(&self, kind: UiSpmKind) -> String {
        match kind {
            UiSpmKind::PlayerName => return "PlayerName.spm".into(),
            UiSpmKind::ConstaIcon => return "ConstaIcon.spm".into(),
            UiSpmKind::ConstagramMenu => return "ConstagramMenu.spm".into(),
            UiSpmKind::ExtraModeCg => return "ExtraModeCG.spm".into(),
            UiSpmKind::BgmName => return "BGMName.spm".into(),
            UiSpmKind::PlayBgmName => return "PlayBGMName.spm".into(),
            UiSpmKind::KeyboardButton => return "KeyboardButton.spm".into(),
            UiSpmKind::ExtraModeTabButton => return "ExtraModeTabButton.spm".into(),
            UiSpmKind::ExtraModeTabSelectButton => return "ExtraModeTabSelectButton.spm".into(),
            UiSpmKind::ExtraMode => {
                return if !self.extra_mode_spm_file.is_empty() {
                    self.extra_mode_spm_file.clone()
                } else {
                    "ExtraMode.spm".into()
                };
            }
            UiSpmKind::MouseCursor => {
                if !self.mouse_cursor_spm_file.is_empty() {
                    return self.mouse_cursor_spm_file.clone();
                }
                return if self.uses_split_ui_spms {
                    "MouseCursor.spm".into()
                } else {
                    self.interface_spm_file.clone()
                };
            }
            _ => {}
        }
        if self.uses_split_ui_spms {
            split_spm_name(kind).to_owned()
        } else if !self.interface_spm_file.is_empty() {
            self.interface_spm_file.clone()
        } else {
            "Interface.spm".into()
        }
    }

    pub fn get_message_font(&self, size_one_based: i32) -> FontSpec {
        let idx = (size_one_based - 1).clamp(0, 5) as usize;
        let f = self.msg_fonts[idx];
        // Honor system.dat (including Update*.pac overrides such as Seifuku Update3.pac
        // msg_fonts[2]=(28,30) vs base Config.pac (41,46)) directly with zero overrides.
        if f.height < 8 {
            return FontSpec::default();
        }
        f
    }

    pub fn get_menu_wallpaper(&self, index: usize) -> Option<&str> {
        self.menu_wallpapers
            .get(index)
            .or_else(|| self.menu_wallpapers.first())
            .filter(|s| !s.is_empty())
            .map(String::as_str)
    }

    pub fn get_system_se(&self, se_idx: i32) -> Option<&str> {
        if se_idx < 0 {
            return None;
        }
        self.system_se_files
            .get(se_idx as usize)
            .filter(|s| !s.is_empty())
            .map(String::as_str)
    }

    pub fn parse_from_system_table(
        &mut self,
        sys: &DatTable,
        vfs: &NexasVfs,
        script_pairs_col: Option<usize>,
        cfg_block_start: Option<usize>,
        screen_w: i32,
        screen_h: i32,
    ) {
        let num_cols = sys.col_count();
        self.uses_split_ui_spms = vfs.exists("MessageWindow.spm");

        // 0. Save folder name (`system.def` セーブフォルダ: col 11 on legacy GIGA titles like Ai Kiss/Aonatsu,
        // col 12 on modern Entergram titles like Seifuku/Nekura) + keycommand.dat
        let mut detected_save_folder = String::new();
        for col in 10..num_cols.min(16) {
            if sys.is_string_col(col) {
                let raw = sys.get_string(0, col, "");
                let s = raw.trim();
                if !s.is_empty()
                    && (s.contains('\\') || s.contains('/'))
                    && !s.to_ascii_lowercase().starts_with("http")
                {
                    detected_save_folder = s.trim_end_matches(['\\', '/']).to_owned();
                    break;
                }
            }
        }
        if detected_save_folder.is_empty() && num_cols > 12 && sys.is_string_col(12) {
            let raw = sys.get_string(0, 12, "");
            let s = raw.trim();
            if !s.to_ascii_lowercase().starts_with("http") {
                detected_save_folder = s.trim_end_matches(['\\', '/']).to_owned();
            }
        }
        self.save_folder_name = detected_save_folder;
        self.parse_keycommand_dat(vfs);

        // 1. Default ADV & Message settings & Input (Mouse/Touch/Gamepad) command bindings
        if let Some(sp_col) = script_pairs_col {
            let mut sp_end = sp_col;
            while sp_end + 1 < num_cols && sys.is_string_col(sp_end) && sys.is_int_col(sp_end + 1)
            {
                sp_end += 2;
            }
            if sp_end + 9 < num_cols && sys.is_int_col(sp_end + 9) {
                let alpha = sys.get_int(0, sp_end + 9, 26);
                if (1..=32).contains(&alpha) {
                    self.default_window_alpha = alpha;
                }
            }
            if sp_end + 14 < num_cols && sys.is_int_col(sp_end + 14) {
                let fm = sys.get_int(0, sp_end + 14, 1);
                if (-1..=2).contains(&fm) {
                    self.default_face_show_mode = fm;
                }
            }
            let font_name_end = cfg_block_start
                .filter(|&b| b > sp_end)
                .unwrap_or_else(|| (sp_end + 120).min(num_cols));
            for c in sp_end..font_name_end {
                if sys.is_string_col(c) {
                    self.default_font_family = sys.get_string(0, c, "").trim().to_owned();
                    if c > sp_end {
                        self.default_msg_speed = sys.get_int(0, c - 1, 16);
                    }
                    if c + 4 < font_name_end {
                        self.default_font_grad = sys.get_int(0, c + 1, 0);
                        self.default_font_bold = sys.get_int(0, c + 2, 0);
                        self.default_font_outline = sys.get_int(0, c + 3, 1);
                        self.default_font_shadow = sys.get_int(0, c + 4, 1);
                    }
                    break;
                }
            }
            // Parse Mouse (8), Touch (10), and Gamepad (15) FUNC_* command bitmasks immediately
            // preceding `cfg_block_start` (exact layout from Config/system.def & configdefineinput.h.)
            if let Some(cfg_start) = cfg_block_start {
                if cfg_start >= 40 {
                    // Gamepad 15 buttons sit at cfg_start-15..cfg_start
                    let gp_start = cfg_start - 15;
                    let gp0 = sys.get_int(0, gp_start, 0);
                    let gp1 = sys.get_int(0, gp_start + 1, 0);
                    if Self::is_valid_func_mask(gp0) && Self::is_valid_func_mask(gp1) && gp0 != 0 {
                        for i in 0..15 {
                            self.default_gamepad_cmds[i] =
                                Self::func_bitmask_to_cmd_anim(sys.get_int(0, gp_start + i, 0));
                        }
                        // Touch 10 gestures sit immediately before Gamepad (gp_start-10..gp_start)
                        let touch_start = gp_start - 10;
                        let t0 = sys.get_int(0, touch_start, 0);
                        let t1 = sys.get_int(0, touch_start + 1, 0);
                        if Self::is_valid_func_mask(t0) && Self::is_valid_func_mask(t1) && (t0 | t1) != 0 {
                            for i in 0..10 {
                                self.default_touch_cmds[i] =
                                    Self::func_bitmask_to_cmd_anim(sys.get_int(0, touch_start + i, 0));
                            }
                            // Mouse 8 slots sit before touch_enable (1 int): touch_start-9..touch_start-1
                            if touch_start >= 9 {
                                let mouse_start = touch_start - 9;
                                let m0 = sys.get_int(0, mouse_start, 0);
                                if Self::is_valid_func_mask(m0) && m0 != 0 {
                                    for i in 0..8 {
                                        self.default_mouse_cmds[i] =
                                            Self::func_bitmask_to_cmd_anim(sys.get_int(0, mouse_start + i, 0));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2. Locate SPM block & face_prefix_col
        let mut last_spm_col: Option<usize> = None;
        if let Some(cfg_start) = cfg_block_start {
            let mut spm_idx = 0usize;
            for c in cfg_start..num_cols {
                if !sys.is_string_col(c) {
                    break;
                }
                let val = sys.get_string(0, c, "").trim().to_owned();
                let low = to_lower_ascii(&val);
                if low.ends_with(".spm") {
                    if spm_idx == 0 {
                        self.interface_spm_file = val.clone();
                    }
                    if low == "extramode.spm" {
                        self.extra_mode_spm_file = val.clone();
                    }
                    if low == "mousecursor.spm" {
                        self.mouse_cursor_spm_file = val.clone();
                    }
                    last_spm_col = Some(c);
                    spm_idx += 1;
                }
            }
        }

        // Resolve mouse cursor SPM and animation index from system.dat.
        if vfs.exists("MouseCursor.spm") {
            self.mouse_cursor_spm_file = "MouseCursor.spm".into();
            self.mouse_cursor_anim_no = 0;
        } else if vfs.exists(&self.interface_spm_file) {
            if let Some(nb) = vfs.read_spm(&self.interface_spm_file) {
                if let Ok(model) = SpmModel::parse(&nb.data, vfs.encoding()) {
                    if let Some(anim_idx) = model.find_anim_using_image("Mouse.png") {
                        self.mouse_cursor_spm_file = self.interface_spm_file.clone();
                        self.mouse_cursor_anim_no = anim_idx;
                    }
                }
            }
        }

        if let Some(last_spm) = last_spm_col {
            let fp = last_spm + 1;
            if fp < num_cols && sys.is_string_col(fp) {
                self.face_prefix = sys.get_string(0, fp, "B");
                let mut name_prefix_col = None;
                for c in (fp + 15)..(fp + 90).min(num_cols.saturating_sub(1)) {
                    if sys.is_string_col(c) && sys.is_string_col(c + 1) {
                        name_prefix_col = Some(c);
                        break;
                    }
                }
                if let Some(npc) = name_prefix_col {
                    let delta = npc - fp;
                    if delta >= 60 {
                        self.kinsoku = sys.get_int(0, fp + 1, 1) != 0;
                        self.auto_indent = sys.get_int(0, fp + 2, 1) != 0;
                        self.novel_lead_space = sys.get_int(0, fp + 3, 1) != 0;
                        for i in 0..4 {
                            self.normal_win_anim[i][0] = sys.get_int(0, fp + 6 + i * 2, -1);
                            self.normal_win_anim[i][1] = sys.get_int(0, fp + 7 + i * 2, -1);
                            self.simple_win_anim[i][0] = sys.get_int(0, fp + 14 + i * 2, -1);
                            self.simple_win_anim[i][1] = sys.get_int(0, fp + 15 + i * 2, -1);
                            self.novel_win_anim[i][0] = sys.get_int(0, fp + 22 + i * 2, -1);
                            self.novel_win_anim[i][1] = sys.get_int(0, fp + 23 + i * 2, -1);
                        }
                        self.msg_line_anim = sys.get_int(0, fp + 30, -1);
                        self.msg_win_x = sys.get_int(0, fp + 31, 0);
                        self.msg_win_y = sys.get_int(0, fp + 32, screen_h - 270);
                        self.novel_win_x = sys.get_int(0, fp + 33, 0);
                        self.novel_win_y = sys.get_int(0, fp + 34, 0);
                        self.msg_text_x = sys.get_int(0, fp + 35, 360);
                        self.msg_text_y = sys.get_int(0, fp + 36, 40);
                        self.novel_text_x = sys.get_int(0, fp + 37, 120);
                        self.novel_text_y = sys.get_int(0, fp + 38, 60);
                        self.msg_text_width = sys.get_int(0, fp + 39, screen_w - 500);
                        self.novel_text_width = sys.get_int(0, fp + 40, screen_w - 240);
                        self.ruby_top_margin = sys.get_int(0, fp + 41, 18);
                        self.novel_msg_margin = sys.get_int(0, fp + 42, 12);
                        self.wait_icon_normal_anim = sys.get_int(0, fp + 44, -1);
                        self.wait_icon_read_anim = sys.get_int(0, fp + 45, -1);
                        self.wait_icon_enter_anim = sys.get_int(0, fp + 46, -1);
                        self.wait_icon_x = sys.get_int(0, fp + 47, 0);
                        self.wait_icon_y = sys.get_int(0, fp + 48, 0);
                        self.already_mark_anim = sys.get_int(0, fp + 49, -1);
                        self.already_mark_x = sys.get_int(0, fp + 50, 0);
                        self.already_mark_y = sys.get_int(0, fp + 51, 0);
                        self.novel_next_icon_anim = sys.get_int(0, fp + 52, -1);
                        self.novel_page_icon_anim = sys.get_int(0, fp + 53, -1);
                        self.face_frame_anim = sys.get_int(0, fp + 56, -1);
                        self.face_x = sys.get_int(0, fp + 57, -1);
                        self.face_y = sys.get_int(0, fp + 58, 0);
                        self.show_name_in_simple = sys.get_int(0, npc - 1, 1) != 0;
                    } else if delta >= 40 {
                        // 2021 transitional schema (e.g. Keiken Zero, 971 cols, delta=45):
                        // adds novel_win/novel_text/novel_icons without 4-pattern window arrays.
                        self.kinsoku = sys.get_int(0, fp + 1, 1) != 0;
                        self.auto_indent = sys.get_int(0, fp + 2, 1) != 0;
                        self.normal_win_anim[0][0] = sys.get_int(0, fp + 4, -1);
                        self.normal_win_anim[0][1] = sys.get_int(0, fp + 5, -1);
                        self.simple_win_anim[0][0] = sys.get_int(0, fp + 6, -1);
                        self.simple_win_anim[0][1] = sys.get_int(0, fp + 7, -1);
                        self.novel_win_anim[0][0] = sys.get_int(0, fp + 8, -1);
                        self.novel_win_anim[0][1] = sys.get_int(0, fp + 9, -1);
                        self.msg_line_anim = sys.get_int(0, fp + 10, -1);
                        self.msg_win_x = sys.get_int(0, fp + 11, 0);
                        self.msg_win_y = sys.get_int(0, fp + 12, screen_h - 270);
                        self.novel_win_x = sys.get_int(0, fp + 13, 0);
                        self.novel_win_y = sys.get_int(0, fp + 14, 0);
                        self.msg_text_x = sys.get_int(0, fp + 15, 360);
                        self.msg_text_y = sys.get_int(0, fp + 16, 40);
                        self.novel_text_x = sys.get_int(0, fp + 17, 100);
                        self.novel_text_y = sys.get_int(0, fp + 18, 100);
                        self.msg_text_width = sys.get_int(0, fp + 19, screen_w - 500);
                        self.novel_text_width = sys.get_int(0, fp + 20, screen_w - 240);
                        self.ruby_top_margin = sys.get_int(0, fp + 21, 18);
                        self.novel_msg_margin = sys.get_int(0, fp + 22, 12);
                        self.wait_icon_normal_anim = sys.get_int(0, fp + 24, -1);
                        self.wait_icon_read_anim = sys.get_int(0, fp + 25, -1);
                        self.wait_icon_enter_anim = sys.get_int(0, fp + 26, -1);
                        self.wait_icon_x = sys.get_int(0, fp + 27, 0);
                        self.wait_icon_y = sys.get_int(0, fp + 28, 0);
                        self.already_mark_anim = sys.get_int(0, fp + 29, -1);
                        self.already_mark_x = sys.get_int(0, fp + 30, 0);
                        self.already_mark_y = sys.get_int(0, fp + 31, 0);
                        self.novel_next_icon_anim = sys.get_int(0, fp + 32, -1);
                        self.novel_page_icon_anim = sys.get_int(0, fp + 33, -1);
                        self.face_frame_anim = sys.get_int(0, fp + 36, -1);
                        self.face_x = sys.get_int(0, fp + 37, -1);
                        self.face_y = sys.get_int(0, fp + 38, 0);
                        self.show_name_in_simple = sys.get_int(0, npc - 1, 0) != 0;
                    } else {
                        self.kinsoku = sys.get_int(0, fp + 1, 1) != 0;
                        self.auto_indent = sys.get_int(0, fp + 2, 1) != 0;
                        self.normal_win_anim[0][0] = sys.get_int(0, fp + 4, -1);
                        self.normal_win_anim[0][1] = sys.get_int(0, fp + 5, -1);
                        self.simple_win_anim[0][0] = sys.get_int(0, fp + 6, -1);
                        self.simple_win_anim[0][1] = sys.get_int(0, fp + 7, -1);
                        self.msg_line_anim = sys.get_int(0, fp + 8, -1);
                        self.msg_win_x = sys.get_int(0, fp + 9, 0);
                        self.msg_win_y = sys.get_int(0, fp + 10, screen_h - 220);
                        self.msg_text_x = sys.get_int(0, fp + 11, 300);
                        self.msg_text_y = sys.get_int(0, fp + 12, 40);
                        self.msg_text_width = sys.get_int(0, fp + 13, screen_w - 500);
                        self.ruby_top_margin = sys.get_int(0, fp + 14, 12);
                        self.wait_icon_normal_anim = sys.get_int(0, fp + 15, -1);
                        self.wait_icon_read_anim = sys.get_int(0, fp + 16, -1);
                        self.wait_icon_enter_anim = sys.get_int(0, fp + 17, -1);
                        self.wait_icon_x = sys.get_int(0, fp + 18, 0);
                        self.wait_icon_y = sys.get_int(0, fp + 19, 0);
                        self.already_mark_anim = sys.get_int(0, fp + 20, -1);
                        self.already_mark_x = sys.get_int(0, fp + 21, 0);
                        self.already_mark_y = sys.get_int(0, fp + 22, 0);
                        self.face_frame_anim = sys.get_int(0, fp + 23, -1);
                        self.face_x = sys.get_int(0, fp + 24, -1);
                        self.face_y = sys.get_int(0, fp + 25, 0);
                        self.show_name_in_simple = sys.get_int(0, npc - 1, 0) != 0;
                    }

                    self.name_prefix = sys.get_string(0, npc, "");
                    self.name_suffix = sys.get_string(0, npc + 1, "");
                    self.name_win_normal_body = sys.get_int(0, npc + 2, -1);
                    self.name_win_normal_frame = sys.get_int(0, npc + 3, -1);
                    self.name_win_simple_body = sys.get_int(0, npc + 4, -1);
                    self.name_win_simple_frame = sys.get_int(0, npc + 5, -1);
                    self.name_win_priority = sys.get_int(0, npc + 6, 1);
                    self.name_win_x = sys.get_int(0, npc + 7, self.msg_win_x + self.msg_text_x);
                    self.name_win_y = sys.get_int(0, npc + 8, self.msg_win_y - 30);
                    self.name_win_no_face_x = sys.get_int(0, npc + 9, self.name_win_x);
                    self.name_win_no_face_y = sys.get_int(0, npc + 10, self.name_win_y);
                    self.name_align = sys.get_int(0, npc + 11, 0);
                    self.name_align_no_face = sys.get_int(0, npc + 12, 0);
                    self.name_text_x = sys.get_int(0, npc + 13, 20);
                    self.name_text_y = sys.get_int(0, npc + 14, 0);
                    self.name_text_no_face_x = sys.get_int(0, npc + 15, self.name_text_x);
                    self.name_text_no_face_y = sys.get_int(0, npc + 16, self.name_text_y);

                    for c in (npc + 20)..(npc + 80).min(num_cols.saturating_sub(1)) {
                        if sys.is_string_col(c) && sys.is_string_col(c + 1) {
                            self.parse_backlog_bars_and_save(sys, c, screen_w, screen_h);
                            break;
                        }
                    }
                }
            }
        }

        self.parse_select_menu_and_title_bars(sys, num_cols);
        self.parse_fonts_and_colors(sys, num_cols);
    }

    fn parse_backlog_bars_and_save(
        &mut self,
        sys: &DatTable,
        bkl_col: usize,
        screen_w: i32,
        screen_h: i32,
    ) {
        if bkl_col >= 5 {
            self.check_win_x = sys.get_int(0, bkl_col - 5, screen_w / 2);
            self.check_win_y = sys.get_int(0, bkl_col - 4, screen_h / 2);
            self.msg_box_anim = sys.get_int(0, bkl_col - 3, -1);
            self.msg_box_x = sys.get_int(0, bkl_col - 2, screen_w / 4);
            self.msg_box_y = sys.get_int(0, bkl_col - 1, screen_h / 3);
            // Walk backward from bkl_col - 6 to find the exact contiguous CheckWindow anim list
            // (12 entries in legacy Ai Kiss [0..11] & Aonatsu [31..42], 14 in Nekura [0..13],
            //  15 in Seifuku [0..13, 15], 17 in Seifuku 2.5 [0..13, 15, 16, 17]).
            let last_col = bkl_col - 6;
            let last_cw = sys.get_int(0, last_col, -1);
            let mut cw_start = last_col;
            while cw_start > 0 && last_col - cw_start < 19 {
                let prev = sys.get_int(0, cw_start - 1, -999);
                if prev >= 0 && prev <= last_cw && (last_cw - prev) <= 24 {
                    cw_start -= 1;
                } else {
                    break;
                }
            }
            let cw_count = (last_col - cw_start + 1).min(18);
            self.check_win_count = cw_count;
            for i in 0..cw_count {
                self.check_win_anims[i] = sys.get_int(0, cw_start + i, -1);
            }
            if cw_count >= 14 {
                // Modern layout (14/15/17 entries): [12] = ReturnTitle, [13] = Exit
                self.check_win_return_title_anim = self.check_win_anims[12];
                self.check_win_exit_anim = self.check_win_anims[13];
            } else if cw_count >= 2 {
                // Legacy 12-entry layout (Ai Kiss / Aonatsu): [10] = ReturnTitle, [11] = Exit
                self.check_win_return_title_anim = self.check_win_anims[cw_count - 2];
                self.check_win_exit_anim = self.check_win_anims[cw_count - 1];
            }
        }

        self.backlog_prefix = sys.get_string(0, bkl_col, "【");
        self.backlog_suffix = sys.get_string(0, bkl_col + 1, "】");
        for i in 0..3 {
            self.backlog_voice_anims[i] = sys.get_int(0, bkl_col + 2 + i, -1);
            self.backlog_voice_cursor_anims[i] = sys.get_int(0, bkl_col + 5 + i, -1);
            self.backlog_text_anims[i] = sys.get_int(0, bkl_col + 15 + i, -1);
            self.backlog_text_cursor_anims[i] = sys.get_int(0, bkl_col + 18 + i, -1);
        }
        self.backlog_voice_icon_anim = sys.get_int(0, bkl_col + 8, -1);
        self.backlog_face_frame_anim = sys.get_int(0, bkl_col + 9, -1);
        self.backlog_voice_x = sys.get_int(0, bkl_col + 10, 120);
        self.backlog_voice_icon_x = sys.get_int(0, bkl_col + 11, 40);
        self.backlog_voice_icon_y = sys.get_int(0, bkl_col + 12, -1);
        self.backlog_face_x = sys.get_int(0, bkl_col + 13, 160);
        self.backlog_face_y = sys.get_int(0, bkl_col + 14, -1);
        self.backlog_text_x = sys.get_int(0, bkl_col + 21, 340);
        self.backlog_msg_x = sys.get_int(0, bkl_col + 22, 20);
        self.backlog_margin_y = sys.get_int(0, bkl_col + 23, 12);

        self.bar_width = sys.get_int(0, bkl_col + 24, 45);
        self.scroll_bar_bg_anim = sys.get_int(0, bkl_col + 26, -1);
        self.scroll_bar_top_anim = sys.get_int(0, bkl_col + 27, -1);
        self.scroll_bar_mid_anim = sys.get_int(0, bkl_col + 28, -1);
        self.scroll_bar_bot_anim = sys.get_int(0, bkl_col + 29, -1);
        self.control_bar_anim = sys.get_int(0, bkl_col + 30, -1);
        self.control_bar_x = sys.get_int(0, bkl_col + 31, 0);

        let cand_modern_w = sys.get_int(0, bkl_col + 78, 0);
        let cand_modern_h = sys.get_int(0, bkl_col + 79, 0);
        let cand_legacy_w = sys.get_int(0, bkl_col + 71, 0);
        let cand_legacy_h = sys.get_int(0, bkl_col + 72, 0);

        let save_start = if (250..=900).contains(&cand_modern_w)
            && (80..=400).contains(&cand_modern_h)
        {
            self.control_bar_init_locked = sys.get_int(0, bkl_col + 32, 1) != 0;
            self.system_bar_anim = sys.get_int(0, bkl_col + 37, -1);
            self.system_bar_x = sys.get_int(0, bkl_col + 38, 0);
            self.auto_mode_bar_anim = sys.get_int(0, bkl_col + 39, -1);
            self.auto_mode_bar_x = sys.get_int(0, bkl_col + 40, 0);
            self.skip_mode_bar_anim = sys.get_int(0, bkl_col + 42, -1);
            self.skip_mode_bar_x = sys.get_int(0, bkl_col + 43, 0);
            self.quick_config_anim = sys.get_int(0, bkl_col + 45, -1);
            self.extra_mode_bar_anim = sys.get_int(0, bkl_col + 47, -1);
            self.extra_mode_bar_x = sys.get_int(0, bkl_col + 48, 0);
            self.extra_mode_ctrl_bar_anim = sys.get_int(0, bkl_col + 49, -1);
            self.extra_mode_ctrl_bar_x = sys.get_int(0, bkl_col + 50, 0);
            self.sound_bar_anim = sys.get_int(0, bkl_col + 51, -1);
            self.sound_bar_gauge_anim = sys.get_int(0, bkl_col + 52, -1);
            self.sound_bar_x = sys.get_int(0, bkl_col + 53, 827);
            self.sound_bar_bgm_x = sys.get_int(0, bkl_col + 54, 25);
            self.sound_bar_bgm_y = sys.get_int(0, bkl_col + 55, 14);
            for k in 0..12 {
                self.sound_bar_time_anims[k] = sys.get_int(0, bkl_col + 56 + k, -1);
            }
            self.sound_bar_time_x = sys.get_int(0, bkl_col + 68, 570);
            self.sound_bar_time_y = sys.get_int(0, bkl_col + 69, 23);
            self.sound_bar_time_spacing = sys.get_int(0, bkl_col + 70, 12);
            self.sound_bar_slash_spacing = sys.get_int(0, bkl_col + 71, 12);
            self.tab_bar_save_anim = sys.get_int(0, bkl_col + 75, -1);
            self.tab_bar_config_anim = sys.get_int(0, bkl_col + 76, -1);
            self.tab_bar_y = sys.get_int(0, bkl_col + 77, 40);
            Some((bkl_col + 78, true))
        } else {
            self.control_bar_init_locked = true;
            self.system_bar_anim = sys.get_int(0, bkl_col + 35, -1);
            self.system_bar_x = sys.get_int(0, bkl_col + 36, 0);
            self.auto_mode_bar_anim = sys.get_int(0, bkl_col + 37, -1);
            self.auto_mode_bar_x = sys.get_int(0, bkl_col + 38, 0);
            self.skip_mode_bar_anim = sys.get_int(0, bkl_col + 39, -1);
            self.skip_mode_bar_x = sys.get_int(0, bkl_col + 40, 0);
            self.quick_config_anim = sys.get_int(0, bkl_col + 41, -1);
            self.extra_mode_bar_anim = sys.get_int(0, bkl_col + 43, -1);
            self.extra_mode_bar_x = sys.get_int(0, bkl_col + 44, 0);
            self.extra_mode_ctrl_bar_anim = sys.get_int(0, bkl_col + 45, -1);
            self.extra_mode_ctrl_bar_x = sys.get_int(0, bkl_col + 46, 0);
            self.sound_bar_anim = sys.get_int(0, bkl_col + 47, -1);
            self.sound_bar_gauge_anim = sys.get_int(0, bkl_col + 48, -1);
            self.sound_bar_x = sys.get_int(0, bkl_col + 49, 422);
            self.sound_bar_bgm_x = 16;
            self.sound_bar_bgm_y = 3;
            for k in 0..12 {
                self.sound_bar_time_anims[k] = sys.get_int(0, bkl_col + 50 + k, -1);
            }
            self.sound_bar_time_x = sys.get_int(0, bkl_col + 62, 530);
            self.sound_bar_time_y = sys.get_int(0, bkl_col + 63, 15);
            self.sound_bar_time_spacing = sys.get_int(0, bkl_col + 64, 8);
            self.sound_bar_slash_spacing = sys.get_int(0, bkl_col + 65, 8);
            self.tab_bar_save_anim = sys.get_int(0, bkl_col + 68, -1);
            self.tab_bar_config_anim = sys.get_int(0, bkl_col + 69, -1);
            self.tab_bar_y = sys.get_int(0, bkl_col + 70, 40);
            if cand_legacy_w >= 200 && cand_legacy_h >= 80 {
                Some((bkl_col + 71, false))
            } else {
                None
            }
        };

        if let Some((ss, is_modern)) = save_start {
            if ss + 59 < sys.col_count() {
                self.save_slot_w = sys.get_int(0, ss, 420);
                self.save_slot_h = sys.get_int(0, ss + 1, 150);
                self.save_slot_normal_anim = sys.get_int(0, ss + 2, -1);
                self.save_slot_mark_anim = sys.get_int(0, ss + 3, -1);
                for d in 0..10 {
                    self.save_num_normal_anims[d] = sys.get_int(0, ss + 4 + d, -1);
                }
                self.save_no_data_anim = sys.get_int(0, ss + 38, -1);
                self.save_thumb_frame_anim = sys.get_int(0, ss + 39, -1);
                self.save_slot_count = sys.get_int(0, ss + 40, 12).clamp(1, 20);
                self.save_num_x1 = sys.get_int(0, ss + 41, 24);
                self.save_num_x10 = sys.get_int(0, ss + 42, 20);
                self.save_num_x1_2 = sys.get_int(0, ss + 43, 36);
                self.save_thumb_x = sys.get_int(0, ss + 44, 16);
                self.save_thumb_y = sys.get_int(0, ss + 45, 40);
                self.save_thumb_w = sys.get_int(0, ss + 46, 200);
                self.save_thumb_h = sys.get_int(0, ss + 47, 112);

                // Official Config/savemenu.h layout:
                // Modern (with thumb_ratio + event_x/y):
                //   +48=thumb_ratio, +49/+50=event_x/y, +51..53=tag_x/center/chars,
                //   +54/+55=msg_x/y, +56=msg_chars, +57=msg_lines, +58/+59=time_x/y,
                //   optional +60/+61=player_x/y (games with PlayerName), then SaveInfo (+60..+66 or +62..+68)
                // Legacy GIGA (no thumb_ratio, no event_x/y):
                //   +48..50=tag_x/center/chars, +51/+52=msg_x/y, +53=msg_chars, +54=msg_lines,
                //   +55/+56=time_x/y, +57..+61=SaveInfo, +62=save_show_event_name
                let has_tag_cols = is_modern
                    || (sys.get_int(0, ss + 54, -1) >= 100
                        && sys.get_int(0, ss + 54, -1) < self.save_slot_w
                        && sys.get_int(0, ss + 58, -1) >= 100
                        && sys.get_int(0, ss + 58, -1) < self.save_slot_w);
                if has_tag_cols {
                    let cand_ev_x = sys.get_int(0, ss + 49, 70);
                    let cand_ev_y = sys.get_int(0, ss + 50, 4);
                    if cand_ev_x > 0 && cand_ev_x < self.save_slot_w {
                        self.save_event_x = cand_ev_x;
                        self.save_event_y = cand_ev_y;
                    }
                    self.save_msg_x = sys.get_int(0, ss + 54, 240);
                    self.save_msg_y = sys.get_int(0, ss + 55, 45);
                    self.save_msg_lines = sys.get_int(0, ss + 57, 3).clamp(1, 5);
                    self.save_time_x = sys.get_int(0, ss + 58, 240);
                    self.save_time_y = sys.get_int(0, ss + 59, 130);
                    let cand_px = if ss + 61 < sys.col_count() {
                        sys.get_int(0, ss + 60, -1)
                    } else {
                        -1
                    };
                    let cand_py = if ss + 61 < sys.col_count() {
                        sys.get_int(0, ss + 61, -1)
                    } else {
                        -1
                    };
                    if cand_px >= 100
                        && cand_px < self.save_slot_w
                        && cand_py >= 80
                        && cand_py < self.save_slot_h
                        && cand_px != self.save_no_data_anim
                    {
                        self.save_player_x = cand_px;
                        self.save_player_y = cand_py;
                        self.save_show_event_name =
                            ss + 68 < sys.col_count() && sys.get_int(0, ss + 68, 0) != 0;
                    } else {
                        self.save_show_event_name =
                            ss + 66 < sys.col_count() && sys.get_int(0, ss + 66, 0) != 0;
                    }
                } else {
                    self.save_event_x = 46;
                    self.save_event_y = 6;
                    self.save_msg_x = sys.get_int(0, ss + 51, 210);
                    self.save_msg_y = sys.get_int(0, ss + 52, 40);
                    self.save_msg_lines = sys.get_int(0, ss + 54, 3).clamp(1, 5);
                    self.save_time_x = sys.get_int(0, ss + 55, 210);
                    self.save_time_y = sys.get_int(0, ss + 56, 122);
                    self.save_show_event_name =
                        ss + 62 < sys.col_count() && sys.get_int(0, ss + 62, 0) != 0;
                }
            }
        }
    }

    fn parse_select_menu_and_title_bars(&mut self, sys: &DatTable, num_cols: usize) {
        let mut sample_end = None;
        let scan_start = if num_cols < 900 { 120 } else { 450 };
        for c in scan_start..num_cols.saturating_sub(7) {
            let prev_is_int = c == 0 || !sys.is_string_col(c - 1);
            let next_is_int = !sys.is_string_col(c + 7);
            if prev_is_int && next_is_int && (0..7).all(|k| sys.is_string_col(c + k)) {
                sample_end = Some(c + 6);
                break;
            }
        }

        // Helper: find SelectMenu (6 sequential anims + min_w + step_y) and optional HelpChip (9 sequential anims)
        let find_select_and_help = |start: usize, end: usize, require_help: bool| -> Option<(usize, Option<usize>)> {
            let lim = end.min(num_cols.saturating_sub(8));
            for c in start..lim {
                let a0 = sys.get_int(0, c, -999);
                if !(0..=600).contains(&a0) {
                    continue;
                }
                if !(1..6).all(|k| sys.get_int(0, c + k, -999) == a0 + k as i32) {
                    continue;
                }
                let min_w = sys.get_int(0, c + 6, 0);
                let step_y = sys.get_int(0, c + 7, 0);
                if !(120..=1200).contains(&min_w) || !(24..=250).contains(&step_y) {
                    continue;
                }
                let mut help_col = None;
                for off in [8usize, 9] {
                    if c + off + 8 < num_cols {
                        let h0 = sys.get_int(0, c + off, -999);
                        if (0..=600).contains(&h0)
                            && (1..9).all(|k| sys.get_int(0, c + off + k, -999) == h0 + k as i32)
                        {
                            help_col = Some(c + off);
                            break;
                        }
                    }
                }
                if !require_help || help_col.is_some() {
                    return Some((c, help_col));
                }
            }
            None
        };

        let (sel_match, virtual_se) = if let Some(se) = sample_end {
            // Parse ADV Display Sample strings & preceding 15 ints (Config/system.def lines 783..802)
            if let Some(s0) = se.checked_sub(6) {
                self.adv_sample.speaker = sys.get_string(0, s0, "").trim().to_owned();
                self.adv_sample.message = sys.get_string(0, s0 + 1, "").trim().to_owned();
                for k in 0..5 {
                    self.adv_sample.sample_messages[k] =
                        sys.get_string(0, s0 + 2 + k, "").trim().to_owned();
                }
                if s0 >= 15 {
                    let b = s0 - 15;
                    // Modern schema (15 ints): [win_type, x, y, w, h, prio, bg_vis, st0, pos0, st1, pos1, st2, pos2, st3, pos3]
                    // Legacy schema (Aonatsu, 13 ints shifted): [x=684, y=101, w=545, h=307, bg=756, st0=380, pos0=107, -1..]
                    let cw = sys.get_int(0, b + 3, 0);
                    let ch = sys.get_int(0, b + 4, 0);
                    if (200..=1600).contains(&cw) && (120..=900).contains(&ch) {
                        self.adv_sample.win_type = sys.get_int(0, b, 0);
                        self.adv_sample.x = sys.get_int(0, b + 1, 0);
                        self.adv_sample.y = sys.get_int(0, b + 2, 0);
                        self.adv_sample.width = cw;
                        self.adv_sample.height = ch;
                        self.adv_sample.prio_fix = sys.get_int(0, b + 5, 0) != 0;
                        self.adv_sample.bg_visual_no = sys.get_int(0, b + 6, -1);
                        for k in 0..4 {
                            self.adv_sample.stands[k] = (
                                sys.get_int(0, b + 7 + k * 2, -1),
                                sys.get_int(0, b + 8 + k * 2, -1),
                            );
                        }
                    } else {
                        let lw = sys.get_int(0, b + 4, 0);
                        let lh = sys.get_int(0, b + 5, 0);
                        if (200..=1200).contains(&lw) && (120..=700).contains(&lh) {
                            self.adv_sample.win_type = 0;
                            self.adv_sample.x = sys.get_int(0, b + 2, 0);
                            self.adv_sample.y = sys.get_int(0, b + 3, 0);
                            self.adv_sample.width = lw;
                            self.adv_sample.height = lh;
                            self.adv_sample.bg_visual_no = sys.get_int(0, b + 6, -1);
                            for k in 0..4 {
                                self.adv_sample.stands[k] = (
                                    sys.get_int(0, b + 7 + k * 2, -1),
                                    sys.get_int(0, b + 8 + k * 2, -1),
                                );
                            }
                        }
                    }
                }
            }
            // Start searching for SelectMenu at se + 25 (past ConfigMenu + TitleBar) so legacy games
            // like Aonatsu never mis-match ConfigMenu[115..120] as SelectMenu.
            (find_select_and_help(se + 25, se + 70, false), Some(se))
        } else {
            // Some builds (e.g. AQUARIUM) omit the 7 inline ADV sample strings from System.dat
            // (moving sample text to .lngt / ConfigString) while keeping the exact SelectMenu +
            // HelpChip + ExtraMode int layout directly after ConfigMenu.
            let found = find_select_and_help(scan_start, num_cols.saturating_sub(16), true);
            let vse = found.and_then(|(sel_c, _)| {
                let se_cand = sel_c.checked_sub(35)?;
                // Verify ConfigMenu anims at se_cand + 10..18 and ADV Sample ints at se_cand - 14
                if se_cand >= 14 {
                    let b = se_cand - 14;
                    let cw = sys.get_int(0, b + 3, 0);
                    let ch = sys.get_int(0, b + 4, 0);
                    if (200..=1600).contains(&cw) && (120..=900).contains(&ch) {
                        self.adv_sample.win_type = sys.get_int(0, b, 0);
                        self.adv_sample.x = sys.get_int(0, b + 1, 0);
                        self.adv_sample.y = sys.get_int(0, b + 2, 0);
                        self.adv_sample.width = cw;
                        self.adv_sample.height = ch;
                        self.adv_sample.prio_fix = sys.get_int(0, b + 5, 0) != 0;
                        self.adv_sample.bg_visual_no = sys.get_int(0, b + 6, -1);
                        for k in 0..4 {
                            self.adv_sample.stands[k] = (
                                sys.get_int(0, b + 7 + k * 2, -1),
                                sys.get_int(0, b + 8 + k * 2, -1),
                            );
                        }
                    }
                }
                Some(se_cand)
            });
            (found, vse)
        };

        // ConfigMenu VoiceTab, FontColorDropDownList, and 9 tab background anims sit right after sample_end.
        // sample_end = last of the 7 sample strings (col 596 in Seifuku, 598 in Seifuku 2.5, 595 in Nekura, 509 in Aonatsu),
        // or sel_c - 35 in stringless builds (col 587 in AQUARIUM):
        // +1: voice_tab_bar_anim, +2: voice_tab_x, +3: voice_tab_y, +4..5: voice_state,
        // +6..8: font_color_list_top/center/bottom, +9: command_button_anim, +10..18: config_menu_anims[0..9]
        if let Some(se) = virtual_se {
            if se + 18 < num_cols {
                self.voice_tab_bar_anim = sys.get_int(0, se + 1, -1);
                self.voice_tab_x = sys.get_int(0, se + 2, 267);
                self.voice_tab_y = sys.get_int(0, se + 3, 446);
                self.font_color_list_anims[0] = sys.get_int(0, se + 6, -1);
                self.font_color_list_anims[1] = sys.get_int(0, se + 7, -1);
                self.font_color_list_anims[2] = sys.get_int(0, se + 8, -1);
                for i in 0..9 {
                    if sys.is_int_col(se + 10 + i) {
                        self.config_menu_anims[i] = sys.get_int(0, se + 10 + i, -1);
                    }
                }
            }
        }

        if let Some((c, help_col)) = sel_match {
            let a0 = sys.get_int(0, c, -999);
            let min_w = sys.get_int(0, c + 6, 0);
            let step_y = sys.get_int(0, c + 7, 0);
            self.select_left_anim = a0;
            self.select_center_anim = a0 + 1;
            self.select_right_anim = a0 + 2;
            self.select_sel_left_anim = a0 + 3;
            self.select_sel_center_anim = a0 + 4;
            self.select_sel_right_anim = a0 + 5;
            self.select_min_width = min_w;
            self.select_step_y = step_y;
            for t in 0..8 {
                if let Some(tc) = c.checked_sub(8 - t) {
                    if sys.is_int_col(tc) {
                        self.title_bar_anims[t] = sys.get_int(0, tc, -1);
                    }
                }
            }
            if let Some(hc) = help_col {
                let h0 = sys.get_int(0, hc, -999);
                for k in 0..9 {
                    self.help_chip_anims[k] = h0 + k as i32;
                }
                self.parse_extra_mode_block(sys, hc, num_cols);
            }
        }
    }

    fn parse_fonts_and_colors(&mut self, sys: &DatTable, num_cols: usize) {
        let (font_start, stride) = if let Some(s) = Self::find_font_block(sys, num_cols, 11) {
            (s, 11usize)
        } else if let Some(s) = Self::find_font_block(sys, num_cols, 8) {
            (s, 8usize)
        } else {
            return;
        };

        for i in 0..6 {
            self.msg_fonts[i] = Self::read_font_spec(sys, font_start + i * stride, stride);
        }
        self.ruby_font = Self::read_font_spec(sys, font_start + 6 * stride, stride);
        self.name_font = Self::read_font_spec(sys, font_start + 7 * stride, stride);
        self.choice_font = Self::read_font_spec(sys, font_start + 8 * stride, stride);
        self.help_font = Self::read_font_spec(sys, font_start + 9 * stride, stride);
        if font_start + 11 * stride <= num_cols {
            self.info_msg_font = Self::read_font_spec(sys, font_start + 10 * stride, stride);
        }
        if font_start + 12 * stride <= num_cols {
            self.bgm_title_font = Self::read_font_spec(sys, font_start + 11 * stride, stride);
        }
        if font_start + 16 * stride <= num_cols {
            self.save_msg_font = Self::read_font_spec(sys, font_start + 14 * stride, stride);
            self.save_time_font = Self::read_font_spec(sys, font_start + 15 * stride, stride);
        }

        if let Some(cs) = font_start.checked_sub(66) {
            if sys.is_int_col(cs) {
                self.select_seen_color = Self::read_rgb(sys, cs + 3, 0xFF808080);
                self.select_unseen_color = Self::read_rgb(sys, cs + 6, 0xFFFFFFFF);
                self.help_chip_color = Self::read_rgb(sys, cs + 15, 0xFF00DCFF);
                self.save_comment_color = Self::read_rgb(sys, cs + 24, 0xFFFFFF00);
                self.save_time_color = Self::read_rgb(sys, cs + 27, 0xFFFFFF00);
                self.no_data_color = Self::read_rgb(sys, cs + 30, 0xFFF8FB11);
                self.info_msg_color = Self::read_rgb(sys, cs + 51, 0xFF00FF00);
                self.info_msg_special_color = Self::read_rgb(sys, cs + 54, 0xFF00FFFF);
                self.info_msg_error_color = Self::read_rgb(sys, cs + 57, 0xFFFF0000);
                self.info_msg_frame_color = Self::read_rgb(sys, cs + 60, 0xFF000040);
                self.bgm_title_color = Self::read_rgb(sys, cs + 63, 0xFF00DCFF);
            }
        }
    }

    fn parse_extra_mode_block(&mut self, sys: &DatTable, help_col: usize, num_cols: usize) {
        // After HelpChip[0..9], +9..+12 is Loading (4 ints), then ExtraMode starts around +13
        let search_start = help_col + 13;
        if search_start + 30 >= num_cols {
            return;
        }
        // Locate cg_thumb_prefix string column ("T_" etc.) around search_start + 15..+45
        let mut prefix_col = None;
        for c in (search_start + 15)..(search_start + 45).min(num_cols) {
            if sys.is_string_col(c) {
                prefix_col = Some(c);
                break;
            }
        }
        let Some(pc) = prefix_col else {
            return;
        };
        // Across BOTH older (Ai Kiss 1280x720) and newer (Seifuku 1920x1080) NeXAS schemas,
        // ExtraMode header starts at exactly `pc - 26` (verified by anim indices 0..7 at pc-19..pc-12).
        let em = if pc >= 26
            && sys.get_int(0, pc - 19, -1) == 0
            && sys.get_int(0, pc - 18, -1) == 1
            && sys.get_int(0, pc - 17, -1) == 2
        {
            pc - 26
        } else {
            let mut fallback = search_start;
            let probe_tabs = sys.get_int(0, fallback + 4, -1);
            let next_tabs = sys.get_int(0, fallback + 5, -1);
            if !(0..=16).contains(&probe_tabs) && (0..=16).contains(&next_tabs) {
                fallback += 1;
            }
            fallback
        };
        let mut cfg = ExtraModeConfig::default();
        cfg.cg_bg_vis = sys.get_int(0, em, -1);
        cfg.music_bg_vis = sys.get_int(0, em + 1, -1);
        cfg.replay_bg_vis = sys.get_int(0, em + 2, -1);
        cfg.event_bg_vis = sys.get_int(0, em + 3, -1);
        cfg.cg_tab_count = sys.get_int(0, em + 4, 4).clamp(0, 16);
        cfg.replay_tab_count = sys.get_int(0, em + 5, 0).clamp(0, 16);
        cfg.event_tab_count = sys.get_int(0, em + 6, 0).clamp(0, 16);
        cfg.cg_thumb_anim = sys.get_int(0, em + 7, 0);
        cfg.cg_frame_anim = sys.get_int(0, em + 8, 1);
        cfg.replay_thumb_anim = sys.get_int(0, em + 9, 2);
        cfg.replay_frame_anim = sys.get_int(0, em + 10, 3);
        cfg.music_btn_anim = sys.get_int(0, em + 11, 4);
        cfg.event_btn_anim = sys.get_int(0, em + 12, 5);
        cfg.chara_left_arrow_anim = sys.get_int(0, em + 13, 6);
        cfg.chara_right_arrow_anim = sys.get_int(0, em + 14, 7);
        if pc >= em + 26 {
            cfg.show_total_rate = sys.get_int(0, em + 15, 0) != 0;
            cfg.show_char_rate = sys.get_int(0, em + 16, 0) != 0;
            cfg.total_rate_anim = sys.get_int(0, em + 17, -1);
            cfg.total_rate_x = sys.get_int(0, em + 18, 400);
            cfg.total_rate_h = sys.get_int(0, em + 19, 70);
        }
        if pc >= 6 {
            cfg.cg_tab_frame_anim = sys.get_int(0, pc - 6, 0);
            cfg.cg_tab_frame_y = sys.get_int(0, pc - 5, 118);
            cfg.cg_tab_btn_rel_y = sys.get_int(0, pc - 4, 0);
            cfg.cg_tab_btn_h = sys.get_int(0, pc - 3, 150).max(24);
            cfg.cg_rate_rel_x = sys.get_int(0, pc - 2, 25);
            cfg.cg_rate_rel_y = sys.get_int(0, pc - 1, 40);
        }
        cfg.cg_thumb_prefix = sys.get_string(0, pc, "T_").trim().to_owned();
        // Newer NeXAS (Seifuku/Nekura) stores `special_name_flag` (0) at pc+1 before cg_cols at pc+2;
        // older NeXAS (Ai Kiss/Aonatsu) places cg_cols directly at pc+1.
        let cg_off = if pc + 13 < num_cols && sys.get_int(0, pc + 1, -1) == 0 {
            2usize
        } else {
            1usize
        };
        if pc + cg_off + 11 < num_cols {
            let cg_cols = sys.get_int(0, pc + cg_off, 3);
            let cg_rows = sys.get_int(0, pc + cg_off + 1, 3);
            if (1..=8).contains(&cg_cols) && (1..=8).contains(&cg_rows) {
                cfg.cg_cols = cg_cols;
                cfg.cg_rows = cg_rows;
                cfg.cg_start_x = sys.get_int(0, pc + cg_off + 2, 495);
                cfg.cg_start_y = sys.get_int(0, pc + cg_off + 3, 125);
                cfg.cg_step_x = sys.get_int(0, pc + cg_off + 4, 448).max(60);
                cfg.cg_step_y = sys.get_int(0, pc + cg_off + 5, 266).max(60);
            }
            let m_base = pc + cg_off + 6;
            let mus_cols = sys.get_int(0, m_base, 2);
            let mus_rows = sys.get_int(0, m_base + 1, 8);
            if (1..=6).contains(&mus_cols) && (1..=20).contains(&mus_rows) {
                cfg.music_cols = mus_cols;
                cfg.music_rows = mus_rows;
                cfg.music_start_x = sys.get_int(0, m_base + 2, 60);
                cfg.music_start_y = sys.get_int(0, m_base + 3, 130);
                cfg.music_step_x = sys.get_int(0, m_base + 4, 879).max(80);
                cfg.music_step_y = sys.get_int(0, m_base + 5, 108).max(32);
            }
        }
        // Replay block starts around pc + 18..+26 with replay_thumb_prefix string
        for rc in (pc + 14)..(pc + 28).min(num_cols.saturating_sub(7)) {
            if sys.is_string_col(rc) {
                if rc >= 5 {
                    cfg.replay_tab_frame_y = sys.get_int(0, rc - 5, 0);
                    cfg.replay_tab_btn_rel_y = sys.get_int(0, rc - 4, 80);
                    cfg.replay_tab_btn_h = sys.get_int(0, rc - 3, 140).max(24);
                }
                cfg.replay_thumb_prefix = sys.get_string(0, rc, "T_").trim().to_owned();
                let r_off = if rc + 7 < num_cols && sys.get_int(0, rc + 1, -1) == 0 {
                    2usize
                } else {
                    1usize
                };
                if rc + r_off + 5 < num_cols {
                    let rcols = sys.get_int(0, rc + r_off, 3);
                    let rrows = sys.get_int(0, rc + r_off + 1, 3);
                    if (1..=8).contains(&rcols) && (1..=8).contains(&rrows) {
                        cfg.replay_cols = rcols;
                        cfg.replay_rows = rrows;
                        cfg.replay_start_x = sys.get_int(0, rc + r_off + 2, 495);
                        cfg.replay_start_y = sys.get_int(0, rc + r_off + 3, 125);
                        cfg.replay_step_x = sys.get_int(0, rc + r_off + 4, 448).max(60);
                        cfg.replay_step_y = sys.get_int(0, rc + r_off + 5, 266).max(60);
                    }
                }
                break;
            }
        }
        self.extra_mode = cfg;
    }

    fn find_font_block(sys: &DatTable, num_cols: usize, stride: usize) -> Option<usize> {
        let start_min = num_cols.saturating_sub(380);
        let start_max = num_cols.saturating_sub(stride * 9);
        for c in start_min..=start_max {
            let mut ok = true;
            for f in 0..6 {
                let b = c + f * stride;
                if !sys.is_int_col(b) || !sys.is_int_col(b + stride - 1) {
                    ok = false;
                    break;
                }
                let w = sys.get_int(0, b, 0);
                let h = sys.get_int(0, b + 1, 0);
                let cs = sys.get_int(0, b + 2, -99);
                let ls = sys.get_int(0, b + 3, -99);
                let grad = sys.get_int(0, b + 4, 99);
                let bold = sys.get_int(0, b + 5, 99);
                let out = sys.get_int(0, b + 6, 99);
                let shd = sys.get_int(0, b + 7, 99);
                if !(8..=180).contains(&w)
                    || !(8..=180).contains(&h)
                    || !(-4..=20).contains(&cs)
                    || !(0..=80).contains(&ls)
                {
                    ok = false;
                    break;
                }
                if !(-1..=4).contains(&grad)
                    || !(-1..=4).contains(&bold)
                    || !(-1..=4).contains(&out)
                    || !(-1..=4).contains(&shd)
                {
                    ok = false;
                    break;
                }
                if stride == 11 {
                    let r = sys.get_int(0, b + 8, -1);
                    let g = sys.get_int(0, b + 9, -1);
                    let bl = sys.get_int(0, b + 10, -1);
                    if !(0..=255).contains(&r)
                        || !(0..=255).contains(&g)
                        || !(0..=255).contains(&bl)
                    {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                let ruby_h = sys.get_int(0, c + 6 * stride + 1, 999);
                if (6..=30).contains(&ruby_h) {
                    return Some(c);
                }
            }
        }
        None
    }

    pub fn is_valid_func_mask(mask: i32) -> bool {
        if mask == 0 {
            return true;
        }
        let u = mask as u32;
        if (u & 0x1000_0000) != 0 {
            return (u & 0x0FFF_FFFF).is_power_of_two();
        }
        (u & 0xF000_0000) == 0 && u.is_power_of_two()
    }

    /// Convert a NeXAS `FUNC_*` bitmask (from `Script/script.h` / `keycommand.dat` / `system.dat`)
    /// into its 1-based `Command.spm` animation index (`Config/commandanimeno.h`), or `0` if unassigned.
    pub fn func_bitmask_to_cmd_anim(mask: i32) -> i32 {
        let u = mask as u32;
        if u == 0 {
            return 0;
        }
        if u == 0x1000_0001 {
            return 29; // TIPS
        }
        let low = u & 0x0FFF_FFFF;
        if low == 0 {
            return 0;
        }
        let bit = low.trailing_zeros() as i32;
        if bit <= 26 {
            bit + 1 // bit 0 (FUNC_CLOSEWINDOW) -> Command.spm[1] .. bit 26 (FUNC_BOOST) -> Command.spm[27]
        } else {
            0
        }
    }

    fn parse_keycommand_dat(&mut self, vfs: &NexasVfs) {
        self.default_keyboard_cmds.clear();
        let Some(nb) = vfs
            .read_config("keycommand.dat")
            .or_else(|| vfs.read_config("keycommand.datu8"))
        else {
            return;
        };
        let is_u8 = to_lower_ascii(&nb.resolved_name).ends_with("u8");
        if let Ok(tab) = DatTable::parse(&nb.data, is_u8, vfs.encoding()) {
            let cols = tab.col_count();
            if tab.row_count() > 0 && cols >= 82 {
                self.default_keyboard_cmds = (0..cols)
                    .map(|c| Self::func_bitmask_to_cmd_anim(tab.get_int(0, c, 0)))
                    .collect();
            }
        }
    }

    fn read_font_spec(sys: &DatTable, b: usize, stride: usize) -> FontSpec {
        let mut f = FontSpec::default();
        if b + stride > sys.col_count() {
            return f;
        }
        f.width = sys.get_int(0, b, 32);
        f.height = sys.get_int(0, b + 1, 34);
        f.char_spacing = sys.get_int(0, b + 2, 1);
        f.line_spacing = sys.get_int(0, b + 3, 14);
        f.grad_type = sys.get_int(0, b + 4, -1);
        f.bold = sys.get_int(0, b + 5, -1);
        f.outline = sys.get_int(0, b + 6, -1);
        f.shadow = sys.get_int(0, b + 7, -1);
        if stride >= 11 {
            f.outline_r = sys.get_int(0, b + 8, 0).clamp(0, 255) as u8;
            f.outline_g = sys.get_int(0, b + 9, 0).clamp(0, 255) as u8;
            f.outline_b = sys.get_int(0, b + 10, 0).clamp(0, 255) as u8;
        }
        f
    }

    fn read_rgb(sys: &DatTable, col: usize, fallback: u32) -> u32 {
        if col + 2 >= sys.col_count() {
            return fallback;
        }
        let r = sys.get_int(0, col, -1);
        let g = sys.get_int(0, col + 1, -1);
        let b = sys.get_int(0, col + 2, -1);
        if !(0..=255).contains(&r) || !(0..=255).contains(&g) || !(0..=255).contains(&b) {
            return fallback;
        }
        0xFF000000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }

    pub fn parse_buttons(&mut self, btn_tab: &DatTable) {
        self.button_categories.clear();
        self.config_sections.clear();
        self.scroll_bar_buttons.clear();
        self.control_bar_buttons.clear();
        self.save_bar_buttons.clear();
        self.save_slot_buttons.clear();
        self.system_bar_buttons.clear();
        self.tab_bar_buttons.clear();
        self.extra_mode_bar_buttons.clear();
        self.extra_mode_ctrl_buttons.clear();
        self.sound_bar_buttons.clear();
        self.voice_tab_buttons.clear();
        self.system_voice_buttons.clear();
        self.command_list_buttons.clear();
        self.mouse_assign_buttons.clear();
        self.check_window_buttons.clear();
        self.config_adv_alpha_slider = None;
        self.config_msg_speed_slider = None;
        self.config_auto_speed_slider = None;
        self.config_skip_speed_slider = None;
        self.config_sound_sliders = Default::default();
        self.config_sound_test_btns = Default::default();

        if btn_tab.row_count() == 0 {
            return;
        }

        let has_cat_end = (0..btn_tab.row_count().min(40))
            .any(|r| btn_tab.get_int(r, 0, 0) == -99999);

        if has_cat_end {
            let mut current = Vec::new();
            for r in 0..btn_tab.row_count() {
                let x = btn_tab.get_int(r, 0, 0);
                if x == -99999 {
                    self.button_categories.push(std::mem::take(&mut current));
                    continue;
                }
                current.push(UiButtonDef {
                    x,
                    y: btn_tab.get_int(r, 1, -1),
                    slider_width: btn_tab.get_int(r, 2, -1),
                    anim_normal: btn_tab.get_int(r, 3, -1),
                    anim_off: btn_tab.get_int(r, 4, -1),
                    anim_cursor: btn_tab.get_int(r, 5, -1),
                    help: btn_tab.get_string(r, 6, ""),
                });
            }
            if !current.is_empty() {
                self.button_categories.push(current);
            }

            if let Some(c) = self.button_categories.get(0) {
                self.scroll_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(1) {
                self.control_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(2) {
                self.save_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(3) {
                self.save_slot_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(4) {
                self.system_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(8) {
                self.tab_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(9) {
                self.sound_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(10) {
                self.extra_mode_ctrl_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(12) {
                self.extra_mode_bar_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(30) {
                self.command_list_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(35) {
                self.mouse_assign_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(36) {
                self.voice_tab_buttons = c.clone();
            }
            if let Some(c) = self.button_categories.get(39) {
                self.system_voice_buttons = c.clone();
            }
            // CheckWindow is cat 13 in standard button.txt (3 entries with negative/positive X offsets around center)
            for cat in self.button_categories.iter().skip(9) {
                if cat.len() == 3
                    && cat[0].x < 0
                    && cat[1].x > 0
                    && cat[0].anim_cursor >= 0
                    && cat[1].anim_cursor >= 0
                {
                    self.check_window_buttons = cat.clone();
                    break;
                }
            }
            if self.check_window_buttons.is_empty() {
                if let Some(c) = self.button_categories.get(13) {
                    self.check_window_buttons = c.clone();
                }
            }
            // Extract native Config sliders from categories 16 (ADV Window Alpha), 24 (Msg Speed),
            // 25 (Auto Speed), 26 (Skip Speed), and 27 (Sound Volumes + Volume Test buttons)
            self.config_adv_alpha_slider = self
                .button_categories
                .get(16)
                .and_then(|c| c.first().cloned())
                .filter(|b| b.slider_width > 0);
            self.config_msg_speed_slider = self
                .button_categories
                .get(24)
                .and_then(|c| c.first().cloned())
                .filter(|b| b.slider_width > 0);
            self.config_auto_speed_slider = self
                .button_categories
                .get(25)
                .and_then(|c| c.first().cloned())
                .filter(|b| b.slider_width > 0);
            self.config_skip_speed_slider = self
                .button_categories
                .get(26)
                .and_then(|c| c.first().cloned())
                .filter(|b| b.slider_width > 0);
            if let Some(snd) = self.button_categories.get(27) {
                let idx_map = [0usize, 1, 3, 5, 9];
                for (slot, &i) in idx_map.iter().enumerate() {
                    if let Some(b) = snd.get(i) {
                        if b.slider_width > 0 && b.anim_normal >= 0 {
                            self.config_sound_sliders[slot] = Some(b.clone());
                        }
                    }
                }
                let test_map = [2usize, 4, 6, 10];
                for (slot, &i) in test_map.iter().enumerate() {
                    if let Some(b) = snd.get(i) {
                        if b.anim_normal >= 0 {
                            self.config_sound_test_btns[slot] = Some(b.clone());
                        }
                    }
                }
            }
            // Populate normalized 21 Config sections from categories 14..35
            for ci in 14..35 {
                self.config_sections.push(
                    self.button_categories
                        .get(ci)
                        .cloned()
                        .unwrap_or_default(),
                );
            }
        } else {
            // Legacy flat button.dat layout (Ai Kiss and Aonatsu use 484 rows without -99999 sentinels).
            let read_row = |r: usize| UiButtonDef {
                x: btn_tab.get_int(r, 0, 0),
                y: btn_tab.get_int(r, 1, -1),
                slider_width: btn_tab.get_int(r, 2, -1),
                anim_normal: btn_tab.get_int(r, 3, -1),
                anim_off: btn_tab.get_int(r, 4, -1),
                anim_cursor: btn_tab.get_int(r, 5, -1),
                help: btn_tab.get_string(r, 6, ""),
            };
            let n = btn_tab.row_count();
            for r in 0..n.min(3) {
                self.scroll_bar_buttons.push(read_row(r));
            }
            for r in 3..n.min(15) {
                self.control_bar_buttons.push(read_row(r));
            }
            for r in 15..n.min(38) {
                self.save_bar_buttons.push(read_row(r));
            }
            for r in 38..n.min(58) {
                self.save_slot_buttons.push(read_row(r));
            }
            for r in 58..n.min(64) {
                self.system_bar_buttons.push(read_row(r));
            }
            for r in 80..n.min(107) {
                self.tab_bar_buttons.push(read_row(r));
            }
            for r in 107..n.min(114) {
                self.sound_bar_buttons.push(read_row(r));
            }
            for r in 114..n.min(116) {
                self.extra_mode_ctrl_buttons.push(read_row(r));
            }
            for r in 121..n.min(126) {
                self.extra_mode_bar_buttons.push(read_row(r));
            }
            for r in 126..n.min(129) {
                self.check_window_buttons.push(read_row(r));
            }
            // Flat 484-row layout has 30 Command List rows (297..327), followed immediately by
            // Keyboard (327..410), Mouse (410..429), TouchPanel (429..440), GamePad (440..456),
            // VoiceTab (456..462), and SystemVoice (474..479).
            for r in 297..n.min(327) {
                self.command_list_buttons.push(read_row(r));
            }
            let try_slider = |r: usize| {
                if r < n {
                    let b = read_row(r);
                    if b.slider_width > 0 && b.anim_normal >= 0 {
                        return Some(b);
                    }
                }
                None
            };
            self.config_adv_alpha_slider = try_slider(147);
            self.config_msg_speed_slider = try_slider(234);
            self.config_auto_speed_slider = try_slider(266);
            self.config_skip_speed_slider = try_slider(270);
            for (slot, &r) in [273usize, 274, 276, 278, 282].iter().enumerate() {
                self.config_sound_sliders[slot] = try_slider(r);
            }
            for (slot, &r) in [275usize, 277, 279, 283].iter().enumerate() {
                if r < n {
                    let b = read_row(r);
                    if b.anim_normal >= 0 {
                        self.config_sound_test_btns[slot] = Some(b);
                    }
                }
            }
            // Populate normalized 21 Config sections from exact flat 484-row button.dat offsets
            let flat_ranges: [(usize, usize); 21] = [
                (129, 143), // 0: ADV Display (14)
                (143, 147), // 1: ADV Stand (4)
                (147, 156), // 2: ADV MsgWin (9)
                (156, 175), // 3: System Func (19)
                (175, 183), // 4: System Behavior (8)
                (183, 191), // 5: System AutoSave (8)
                (191, 193), // 6: System NextJump (2)
                (193, 223), // 7: Display Confirm (30)
                (223, 229), // 8: Display MenuBG (6)
                (229, 234), // 9: Display EffectSpd (5)
                (234, 266), // 10: Msg Display (32)
                (266, 270), // 11: Msg Auto (4)
                (270, 273), // 12: Msg Skip (3)
                (273, 288), // 13: Sound Vol (15)
                (288, 296), // 14: Sound Voice (8)
                (296, 297), // 15: Sound SysVoice (1)
                (297, 327), // 16: Command List (30)
                (327, 410), // 17: Keyboard (83)
                (410, 429), // 18: Mouse (19)
                (429, 440), // 19: TouchPanel (11)
                (440, 456), // 20: GamePad (16)
            ];
            for (start, end) in flat_ranges {
                let mut sec = Vec::new();
                for r in start..end.min(n) {
                    sec.push(read_row(r));
                }
                self.config_sections.push(sec);
            }
            // Voice Tabs (456..462) and System Voice selectors (474..479) in flat 484-row layout
            for r in 456..n.min(462) {
                self.voice_tab_buttons.push(read_row(r));
            }
            for r in 474..n.min(479) {
                self.system_voice_buttons.push(read_row(r));
            }
        }
        // Derive Command icon base anim dynamically (`0` for Command.spm, `361` for Aonatsu Interface.spm.)
        self.command_anim_base = self
            .command_list_buttons
            .first()
            .filter(|b| b.anim_normal > 0)
            .map(|b| b.anim_normal - 1)
            .unwrap_or(0);
    }

    /// Map canonical CheckWindow prompt index (`0=Save, 1=Load, 2=QSave, 3=QLoad, 4=Move, 5=Delete,
    /// 6=Default, 7=DefaultAll, 8=JumpBack, 9=JumpNext, 10=JumpNextEnd, 11=QuickJump,
    /// 12=ReturnTitle, 13=Exit`) cleanly across both 12-entry legacy (Ai Kiss/Aonatsu) and
    /// 14/15/17-entry modern (Seifuku/Seifuku 2.5/Nekura) schemas.
    pub fn check_win_anim_for_canonical(&self, canonical_idx: usize) -> i32 {
        if canonical_idx == 12 && self.check_win_return_title_anim >= 0 {
            return self.check_win_return_title_anim;
        }
        if canonical_idx == 13 && self.check_win_exit_anim >= 0 {
            return self.check_win_exit_anim;
        }
        let mapped_idx = if self.check_win_count > 0 && self.check_win_count <= 12 {
            // Legacy 12-entry layout omits separate JumpNextEnd(10) & QuickJump(11)
            match canonical_idx {
                0..=9 => canonical_idx,
                10 => 9,
                11 => 8,
                12 => self.check_win_count.saturating_sub(2),
                13 => self.check_win_count.saturating_sub(1),
                _ => canonical_idx.min(self.check_win_count.saturating_sub(1)),
            }
        } else {
            canonical_idx
        };
        self.check_win_anims
            .get(mapped_idx)
            .copied()
            .filter(|&a| a >= 0)
            .or_else(|| self.check_win_anims.first().copied().filter(|&a| a >= 0))
            .unwrap_or(canonical_idx as i32)
    }

    pub fn parse_config_strings(&mut self, tab: &DatTable) {
        self.config_strings.clear();
        for r in 0..tab.row_count() {
            self.config_strings.push(ConfigStringPos {
                config_tab: tab.get_int(r, 0, 0),
                x: tab.get_int(r, 1, 0),
                y: tab.get_int(r, 2, 0),
                align: tab.get_int(r, 3, 0),
            });
        }
    }

    pub fn parse_button_ex(&mut self, bex_tab: &DatTable) {
        self.button_ex.clear();
        for r in 0..bex_tab.row_count() {
            self.button_ex.push(UiButtonExDef {
                btn_type: bex_tab.get_int(r, 0, 0),
                config_tab: bex_tab.get_int(r, 1, 0),
                sys_flg: bex_tab.get_int(r, 2, -1),
                flg_val: bex_tab.get_int(r, 3, 0),
                default_val: bex_tab.get_int(r, 4, 0),
                x: bex_tab.get_int(r, 5, 0),
                y: bex_tab.get_int(r, 6, 0),
                slider_width: bex_tab.get_int(r, 7, -1),
                anim_normal: bex_tab.get_int(r, 8, -1),
                anim_off: bex_tab.get_int(r, 9, -1),
                anim_cursor: bex_tab.get_int(r, 10, -1),
                help: bex_tab.get_string(r, 11, ""),
            });
        }
    }

    pub fn parse_button_language(&mut self, bl_tab: &DatTable) {
        self.button_language.clear();
        if bl_tab.col_count() < 11 {
            return;
        }
        for r in 0..bl_tab.row_count() {
            self.button_language.push(UiButtonLangDef {
                btn_type: bl_tab.get_int(r, 0, 0),
                config_tab: bl_tab.get_int(r, 1, 0),
                slt_type: bl_tab.get_int(r, 2, 0),
                lang_id: bl_tab.get_int(r, 3, 1),
                x: bl_tab.get_int(r, 4, 0),
                y: bl_tab.get_int(r, 5, 0),
                slider_width: bl_tab.get_int(r, 6, -1),
                anim_normal: bl_tab.get_int(r, 7, -1),
                anim_off: bl_tab.get_int(r, 8, -1),
                anim_cursor: bl_tab.get_int(r, 9, -1),
                help: bl_tab.get_string(r, 10, ""),
            });
        }
    }

    pub fn parse_player_name(&mut self, pn_tab: &DatTable, vfs: &NexasVfs) {
        if pn_tab.row_count() == 0 || pn_tab.col_count() < 23 {
            return;
        }
        let mut pn = NativePlayerNameConfig::default();
        pn.enabled = pn_tab.get_int(0, 0, 0) != 0;
        pn.defaults = [
            pn_tab.get_string(0, 1, "").trim().to_owned(),
            pn_tab.get_string(0, 2, "").trim().to_owned(),
            pn_tab.get_string(0, 3, "").trim().to_owned(),
        ];
        pn.max_lens = [
            pn_tab.get_int(0, 4, 8).clamp(1, 32) as usize,
            pn_tab.get_int(0, 5, 8).clamp(1, 32) as usize,
            pn_tab.get_int(0, 6, 16).clamp(1, 32) as usize,
        ];
        // playername.def layout (29 cols in Seifuku/Nekura/2.5):
        // 0: enabled, 1..3: defaults[3], 4..6: max_len[3], 7: voice_fix, 8: vibrate
        // 9..10: logo_pos, 11..12: char_pos, 13..14: msg_pos, 15..16: frame_pos
        // 17..22: btn_pos[3] (last, first, nick)
        // 23..28 (when 29 cols): btn_default, btn_ok, btn_title (text_rel omitted in compact 29-col format)
        // or 23..28 text_rel[3] + 29..34 buttons when 35 cols
        pn.frame_pos = (pn_tab.get_int(0, 15, 0), pn_tab.get_int(0, 16, 0));
        pn.btn_pos = [
            (pn_tab.get_int(0, 17, -1), pn_tab.get_int(0, 18, -1)),
            (pn_tab.get_int(0, 19, -1), pn_tab.get_int(0, 20, -1)),
            (pn_tab.get_int(0, 21, -1), pn_tab.get_int(0, 22, -1)),
        ];
        if pn_tab.col_count() >= 35 {
            pn.text_rel = [
                (pn_tab.get_int(0, 23, 0), pn_tab.get_int(0, 24, 0)),
                (pn_tab.get_int(0, 25, 0), pn_tab.get_int(0, 26, 0)),
                (pn_tab.get_int(0, 27, 0), pn_tab.get_int(0, 28, 0)),
            ];
            pn.btn_default_pos = (pn_tab.get_int(0, 29, -1), pn_tab.get_int(0, 30, -1));
            pn.btn_ok_pos = (pn_tab.get_int(0, 31, -1), pn_tab.get_int(0, 32, -1));
            pn.btn_title_pos = (pn_tab.get_int(0, 33, -1), pn_tab.get_int(0, 34, -1));
        } else if pn_tab.col_count() >= 29 {
            pn.btn_default_pos = (pn_tab.get_int(0, 23, -1), pn_tab.get_int(0, 24, -1));
            pn.btn_ok_pos = (pn_tab.get_int(0, 25, -1), pn_tab.get_int(0, 26, -1));
            pn.btn_title_pos = (pn_tab.get_int(0, 27, -1), pn_tab.get_int(0, 28, -1));
        }
        if let Some(nb) = vfs.read_spm("PlayerName.spm") {
            if let Ok(m) = SpmModel::parse(&nb.data, vfs.encoding()) {
                pn.has_seiza_dropdown = m.anims.len() > 10 && m.get_bounds(10, -1).width() > 0;
            }
        }
        self.player_name = pn;
    }

    pub fn resolve_lang_strings(&mut self, lang: &HashMap<String, String>) {
        if lang.is_empty() {
            return;
        }
        let lookup = |s: &mut String| {
            let t = s.trim();
            if let Some(key) = t.strip_prefix('@') {
                if let Some(val) = lang
                    .get(key)
                    .or_else(|| key.strip_prefix('L').and_then(|k| lang.get(k)))
                {
                    *s = val.clone();
                }
            }
        };
        let resolve_vec = |v: &mut Vec<UiButtonDef>| {
            for b in v.iter_mut() {
                lookup(&mut b.help);
            }
        };
        for c in &mut self.button_categories {
            resolve_vec(c);
        }
        for c in &mut self.config_sections {
            resolve_vec(c);
        }
        resolve_vec(&mut self.scroll_bar_buttons);
        resolve_vec(&mut self.control_bar_buttons);
        resolve_vec(&mut self.save_bar_buttons);
        resolve_vec(&mut self.save_slot_buttons);
        resolve_vec(&mut self.system_bar_buttons);
        resolve_vec(&mut self.tab_bar_buttons);
        resolve_vec(&mut self.extra_mode_bar_buttons);
        resolve_vec(&mut self.extra_mode_ctrl_buttons);
        resolve_vec(&mut self.sound_bar_buttons);
        resolve_vec(&mut self.voice_tab_buttons);
        resolve_vec(&mut self.system_voice_buttons);
        resolve_vec(&mut self.command_list_buttons);
        resolve_vec(&mut self.mouse_assign_buttons);
        resolve_vec(&mut self.check_window_buttons);
        for b in &mut self.button_ex {
            lookup(&mut b.help);
        }
        if let Some(b) = &mut self.config_adv_alpha_slider { lookup(&mut b.help); }
        if let Some(b) = &mut self.config_msg_speed_slider { lookup(&mut b.help); }
        if let Some(b) = &mut self.config_auto_speed_slider { lookup(&mut b.help); }
        if let Some(b) = &mut self.config_skip_speed_slider { lookup(&mut b.help); }
        for opt in &mut self.config_sound_sliders {
            if let Some(b) = opt { lookup(&mut b.help); }
        }
        for opt in &mut self.config_sound_test_btns {
            if let Some(b) = opt { lookup(&mut b.help); }
        }
        lookup(&mut self.adv_sample.speaker);
        lookup(&mut self.adv_sample.message);
        for m in &mut self.adv_sample.sample_messages {
            lookup(m);
        }
        for d in &mut self.player_name.defaults {
            lookup(d);
        }
    }

    pub fn parse_font_resources(&mut self, fr_tab: &DatTable, vfs: &NexasVfs) {
        self.bundled_fonts.clear();
        self.font_resources.clear();
        self.primary_font_file.clear();
        for r in 0..fr_tab.row_count() {
            let fname = strip_path(fr_tab.get_string(r, 0, "").trim()).to_owned();
            let fam = fr_tab.get_string(r, 1, "").trim().to_owned();
            if !fname.is_empty() {
                self.font_resources.push((fname.clone(), fam));
                if vfs.exists(&fname) && !self.bundled_fonts.contains(&fname) {
                    self.bundled_fonts.push(fname);
                }
            }
        }
        // Fallback: discover any loose/packed TTF/TTC/OTF font files in VFS
        if self.bundled_fonts.is_empty() {
            for ext in [".ttf", ".ttc", ".otf"] {
                for f in vfs.list_files_with_ext(ext) {
                    if !self.bundled_fonts.contains(&f) {
                        self.bundled_fonts.push(f);
                    }
                }
            }
        }
        // Match default_font_family to font_resources to select the exact game primary font.
        if !self.default_font_family.is_empty() {
            let def_low = to_lower_ascii(&self.default_font_family);
            for (fname, fam) in &self.font_resources {
                if to_lower_ascii(fam) == def_low && vfs.exists(fname) {
                    self.primary_font_file = fname.clone();
                    return;
                }
            }
        }
        if let Some(first) = self.bundled_fonts.first() {
            self.primary_font_file = first.clone();
        }
    }
}
