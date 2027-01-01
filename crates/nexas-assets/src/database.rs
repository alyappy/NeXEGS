use std::collections::HashMap;

use crate::dat_table::DatTable;
use crate::encoding::{decode_bytes, to_lower_ascii, TextEncoding};
use crate::ui_config::NativeUiConfig;
use crate::vfs::{
    GameFolderInfo, NexasVfs, LANGUAGE_CN_CN, LANGUAGE_CN_TW, LANGUAGE_EN,
};

#[derive(Debug, Clone, Default)]
pub struct VisualDef {
    pub r: i32,
    pub g: i32,
    pub b: i32,
    pub scroll_x: i32,
    pub scroll_y: i32,
    pub move_rate_x: i32,
    pub move_rate_y: i32,
    pub zoom: i32,
    pub base_file: String,
    pub parts_file: String,
    pub parts_x: i32,
    pub parts_y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Default)]
pub struct StandDef {
    pub char_no: i32,
    pub stand_name: String,
    pub face_file: String,
    pub face_center_x: i32,
    pub face_center_y: i32,
    pub spm_file: String,
    pub anim_no: i32,
    pub pat_no: i32,
    pub page_no: i32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StandPosDef {
    pub x: i32,
    pub y: i32,
    pub flag: i32,
}

#[derive(Debug, Clone, Default)]
pub struct BgmDef {
    pub file_base_name: String,
    pub title: String,
    pub loop_sample: i32,
    pub volume: i32,
}

#[derive(Debug, Clone, Default)]
pub struct CharDef {
    pub name: String,
    pub font_color_idx: i32,
    pub voice_idx: i32,
    pub voice_vol: i32,
}

#[derive(Debug, Clone, Default)]
pub struct EventDef {
    pub event_type: i32,
    pub title: String,
    pub script_file: String,
    pub bank_no: i32,
    pub area_no: i32,
    pub char_nos: [i32; 8],
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FontColorDef {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Debug, Clone, Default)]
pub struct CgModeEntry {
    pub tab_id: i32,
    pub sys_flg: i32,
    pub visual_nos: Vec<i32>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ReplayModeEntry {
    pub tab_id: i32,
    pub sys_flg: i32,
    pub replay_no: i32,
}

#[derive(Debug, Clone, Default)]
pub struct InstaPostDef {
    pub char_id: i32,
    pub is_story: bool,
    pub post_id: String,
    pub post_type: i32,
    pub anim_idx: i32,
    pub caption: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VoiceTabDef {
    pub anim_normal: i32,
    pub anim_unknown: i32,
    pub sys_flg: i32,
    pub char_idx: i32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemVoiceDef {
    pub char_no: i32,
    pub voice_no: i32,
}

#[derive(Debug, Clone, Default)]
pub struct ProduceInfoDef {
    pub title: String,
    pub char_no: i32,
    pub mode_type: i32,
    pub intro_item_idx: i32,
    pub recovery_item_idx: i32,
    pub outcome_items: [i32; 6],
}

#[derive(Debug, Clone, Default)]
pub struct ProduceItemDef {
    pub stand_no: i32,
    pub message: String,
    pub voice_file: String,
    pub love_delta: i32,
    pub follow_delta: i32,
}

#[derive(Debug, Clone, Default)]
pub struct ProduceChoiceDef {
    pub label: String,
    pub image_id: String,
    pub item_idx: i32,
    pub touch_pos_idx: i32,
}

#[derive(Debug, Clone)]
pub struct GameDatabase {
    pub game_title: String,
    pub exe_file_name: String,
    pub screen_width: i32,
    pub screen_height: i32,
    pub stand_add_y: i32,
    pub stand_zoom_center_y: i32,
    pub stand_rotate_center_y: i32,
    pub stand_blink_min: i32,
    pub stand_blink_max: i32,
    pub stand_blink_half: i32,
    pub stand_blink_close: i32,
    pub link_stand_to_face: bool,
    pub detected_encoding: TextEncoding,

    pub boot_script: String,
    pub boot_bank: i32,
    pub exit_script: String,
    pub exit_bank: i32,
    pub config_script: String,
    pub config_bank: i32,
    pub hide_window_script: String,
    pub hide_window_bank: i32,
    pub show_window_script: String,
    pub show_window_bank: i32,
    pub return_title_script: String,
    pub return_title_bank: i32,
    pub replay_mode_script: String,
    pub replay_mode_bank: i32,
    pub event_mode_script: String,
    pub event_mode_bank: i32,
    pub script_jump_script: String,
    pub script_jump_bank: i32,

    pub default_stand_center_slot: i32,
    pub visuals: Vec<VisualDef>,
    pub stands: Vec<StandDef>,
    pub stand_positions: Vec<StandPosDef>,
    pub bgms: Vec<BgmDef>,
    pub font_colors: Vec<FontColorDef>,
    pub chars: Vec<CharDef>,
    pub events: Vec<EventDef>,
    pub system_voice_files: Vec<String>,
    pub cg_mode_entries: Vec<(i32, i32)>,
    pub cg_mode_full: Vec<CgModeEntry>,
    pub replay_mode_entries: Vec<ReplayModeEntry>,
    pub music_mode_bgms: Vec<i32>,
    pub insta_posts: Vec<InstaPostDef>,
    pub insta_mode_ids: Vec<String>,
    pub consta_mode_bg_vis: i32,
    pub voice_tabs: Vec<VoiceTabDef>,
    pub system_voices: Vec<SystemVoiceDef>,
    pub produce_infos: Vec<ProduceInfoDef>,
    pub produce_items: Vec<ProduceItemDef>,
    pub produce_select_items: Vec<[ProduceChoiceDef; 3]>,
    pub produce_touch_items: Vec<[ProduceChoiceDef; 3]>,
    pub lang_strings: HashMap<String, String>,

    pub ui: NativeUiConfig,
}

impl Default for GameDatabase {
    fn default() -> Self {
        Self {
            game_title: "NeXAS".into(),
            exe_file_name: String::new(),
            screen_width: 1280,
            screen_height: 720,
            stand_add_y: 0,
            stand_zoom_center_y: 0,
            stand_rotate_center_y: 0,
            stand_blink_min: 200,
            stand_blink_max: 800,
            stand_blink_half: 6,
            stand_blink_close: 5,
            link_stand_to_face: true,
            detected_encoding: TextEncoding::ShiftJis,

            boot_script: "system".into(),
            boot_bank: 0,
            exit_script: "system".into(),
            exit_bank: 1,
            config_script: "system".into(),
            config_bank: 2,
            hide_window_script: "system".into(),
            hide_window_bank: 3,
            show_window_script: "system".into(),
            show_window_bank: 4,
            return_title_script: "title".into(),
            return_title_bank: 0,
            replay_mode_script: "replaymode".into(),
            replay_mode_bank: 0,
            event_mode_script: "eventmode".into(),
            event_mode_bank: 0,
            script_jump_script: "scriptjump".into(),
            script_jump_bank: 0,

            default_stand_center_slot: 0,
            visuals: Vec::new(),
            stands: Vec::new(),
            stand_positions: Vec::new(),
            bgms: Vec::new(),
            font_colors: Vec::new(),
            chars: Vec::new(),
            events: Vec::new(),
            system_voice_files: Vec::new(),
            cg_mode_entries: Vec::new(),
            cg_mode_full: Vec::new(),
            replay_mode_entries: Vec::new(),
            music_mode_bgms: Vec::new(),
            insta_posts: Vec::new(),
            insta_mode_ids: Vec::new(),
            consta_mode_bg_vis: -1,
            voice_tabs: Vec::new(),
            system_voices: Vec::new(),
            produce_infos: Vec::new(),
            produce_items: Vec::new(),
            produce_select_items: Vec::new(),
            produce_touch_items: Vec::new(),
            lang_strings: HashMap::new(),

            ui: NativeUiConfig::default(),
        }
    }
}

fn non_empty_or(cand: &str, fallback: &str) -> String {
    let t = cand.trim();
    if t.is_empty() {
        fallback.to_owned()
    } else {
        t.to_owned()
    }
}

impl GameDatabase {
    pub fn load_table(vfs: &NexasVfs, name: &str) -> Option<DatTable> {
        let nb = vfs.read_config(name)?;
        let is_u8 = to_lower_ascii(&nb.resolved_name).ends_with(".datu8");
        DatTable::parse(&nb.data, is_u8, vfs.encoding()).ok()
    }

    pub fn load_all(vfs: &NexasVfs) -> Self {
        let mut db = Self {
            game_title: vfs.root_dir_name().to_owned(),
            ..Default::default()
        };

        let mut visual_cfg = "visual".to_owned();
        let mut stand_cfg = "stand".to_owned();
        let mut stand_pos_cfg = "standpos".to_owned();
        let mut bgm_cfg = "bgm".to_owned();
        let mut char_cfg = "char".to_owned();
        let mut button_cfg = "button".to_owned();
        let mut font_res_cfg = "fontresource".to_owned();
        let mut menu_wp_cfg = "menuwallpaper".to_owned();
        let mut sys_se_cfg = "systemsefilename".to_owned();
        let mut sys_voice_cfg = "systemvoicefilename".to_owned();
        let mut cg_mode_cfg = "cgmode".to_owned();
        let mut replay_mode_cfg = "replaymode".to_owned();
        let mut music_mode_cfg = "musicmode".to_owned();
        let mut extra_dat_candidates: Vec<String> = Vec::new();

        if let Some(sys) = Self::load_table(vfs, "system") {
            if sys.row_count() > 0 {
                db.detected_encoding = sys.detected_encoding;
                let script_pairs_col = db.parse_system_metadata(&sys);
                let cfg_block_start = Self::find_config_filename_block_start(&sys);
                if let Some(cbs) = cfg_block_start {
                    if cbs + 7 < sys.col_count() {
                        visual_cfg = non_empty_or(&sys.get_string(0, cbs + 1, ""), &visual_cfg);
                        stand_cfg = non_empty_or(&sys.get_string(0, cbs + 2, ""), &stand_cfg);
                        stand_pos_cfg =
                            non_empty_or(&sys.get_string(0, cbs + 3, ""), &stand_pos_cfg);
                        bgm_cfg = non_empty_or(&sys.get_string(0, cbs + 4, ""), &bgm_cfg);
                        char_cfg = non_empty_or(&sys.get_string(0, cbs + 6, ""), &char_cfg);
                        button_cfg = non_empty_or(&sys.get_string(0, cbs + 7, ""), &button_cfg);

                        for c in (cbs + 7)..sys.col_count() {
                            if !sys.is_string_col(c) {
                                break;
                            }
                            let fname = sys.get_string(0, c, "").trim().to_owned();
                            if fname.is_empty() {
                                continue;
                            }
                            let low = to_lower_ascii(&fname);
                            if low.ends_with(".spm") {
                                break;
                            }
                            extra_dat_candidates.push(fname.clone());
                            if low.contains("fontresource") {
                                font_res_cfg = fname;
                            } else if low.contains("menuwallpaper") {
                                menu_wp_cfg = fname;
                            } else if low.contains("systemsefilename") {
                                sys_se_cfg = fname;
                            } else if low.contains("systemvoicefilename") {
                                sys_voice_cfg = fname;
                            } else if low == "cgmode.dat" || low == "cgmode.datu8" {
                                cg_mode_cfg = fname;
                            } else if low == "replaymode.dat" || low == "replaymode.datu8" {
                                replay_mode_cfg = fname;
                            } else if low == "musicmode.dat" || low == "musicmode.datu8" {
                                music_mode_cfg = fname;
                            }
                        }
                    }
                }
                db.ui.parse_from_system_table(
                    &sys,
                    vfs,
                    script_pairs_col,
                    cfg_block_start,
                    db.screen_width,
                    db.screen_height,
                );
            }
        }

        if let Some(vis_tab) = Self::load_table(vfs, &visual_cfg) {
            db.visuals.reserve(vis_tab.row_count());
            for i in 0..vis_tab.row_count() {
                db.visuals.push(VisualDef {
                    r: vis_tab.get_int(i, 0, 255),
                    g: vis_tab.get_int(i, 1, 255),
                    b: vis_tab.get_int(i, 2, 255),
                    scroll_x: vis_tab.get_int(i, 3, 0),
                    scroll_y: vis_tab.get_int(i, 4, 0),
                    move_rate_x: vis_tab.get_int(i, 5, 100),
                    move_rate_y: vis_tab.get_int(i, 6, 100),
                    zoom: vis_tab.get_int(i, 7, 100),
                    base_file: vis_tab.get_string(i, 8, ""),
                    parts_file: vis_tab.get_string(i, 9, ""),
                    parts_x: vis_tab.get_int(i, 10, 0),
                    parts_y: vis_tab.get_int(i, 11, 0),
                    width: vis_tab.get_int(i, 12, db.screen_width),
                    height: vis_tab.get_int(i, 13, db.screen_height),
                });
            }
        }

        if let Some(st_tab) = Self::load_table(vfs, &stand_cfg) {
            db.stands.reserve(st_tab.row_count());
            for i in 0..st_tab.row_count() {
                db.stands.push(StandDef {
                    char_no: st_tab.get_int(i, 0, -1),
                    stand_name: st_tab.get_string(i, 1, ""),
                    face_file: st_tab.get_string(i, 2, ""),
                    face_center_x: st_tab.get_int(i, 3, 0),
                    face_center_y: st_tab.get_int(i, 4, 0),
                    spm_file: st_tab.get_string(i, 5, ""),
                    anim_no: st_tab.get_int(i, 6, 0),
                    pat_no: st_tab.get_int(i, 7, -1),
                    page_no: st_tab.get_int(i, 8, -1),
                });
            }
        }

        if let Some(sp_tab) = Self::load_table(vfs, &stand_pos_cfg) {
            db.stand_positions.reserve(sp_tab.row_count());
            for i in 0..sp_tab.row_count() {
                db.stand_positions.push(StandPosDef {
                    x: sp_tab.get_int(i, 0, db.screen_width / 2),
                    y: sp_tab.get_int(i, 1, db.screen_height),
                    flag: sp_tab.get_int(i, 2, 0),
                });
            }
            db.default_stand_center_slot = db.compute_center_stand_slot();
        }

        if let Some(bgm_tab) = Self::load_table(vfs, &bgm_cfg) {
            db.bgms.reserve(bgm_tab.row_count());
            for i in 0..bgm_tab.row_count() {
                db.bgms.push(BgmDef {
                    file_base_name: bgm_tab.get_string(i, 0, ""),
                    title: bgm_tab.get_string(i, 1, ""),
                    loop_sample: bgm_tab.get_int(i, 2, 0),
                    volume: bgm_tab.get_int(i, 3, 100),
                });
            }
        }

        if let Some(fc_tab) = Self::resolve_font_color_table(vfs, &extra_dat_candidates) {
            db.font_colors.reserve(fc_tab.row_count());
            for i in 0..fc_tab.row_count() {
                let r = (fc_tab.get_int(i, 2, 15) * 255 / 15).clamp(0, 255) as u8;
                let g = (fc_tab.get_int(i, 3, 15) * 255 / 15).clamp(0, 255) as u8;
                let b = (fc_tab.get_int(i, 4, 15) * 255 / 15).clamp(0, 255) as u8;
                db.font_colors.push(FontColorDef { r, g, b });
            }
        }

        if let Some(ch_tab) = Self::load_table(vfs, &char_cfg) {
            db.chars.reserve(ch_tab.row_count());
            for i in 0..ch_tab.row_count() {
                db.chars.push(CharDef {
                    name: ch_tab.get_string(i, 0, ""),
                    font_color_idx: ch_tab.get_int(i, 1, -1),
                    voice_idx: ch_tab.get_int(i, 2, -1),
                    voice_vol: ch_tab.get_int(i, 3, 100),
                });
            }
        }

        if let Some(ev_tab) = Self::resolve_event_table(vfs, &extra_dat_candidates) {
            db.events.reserve(ev_tab.row_count());
            for i in 0..ev_tab.row_count() {
                let mut char_nos = [-1i32; 8];
                for k in 0..8 {
                    char_nos[k] = ev_tab.get_int(i, 7 + k, -1);
                }
                db.events.push(EventDef {
                    event_type: ev_tab.get_int(i, 0, 0),
                    title: ev_tab.get_string(i, 1, ""),
                    script_file: ev_tab.get_string(i, 4, ""),
                    bank_no: ev_tab.get_int(i, 5, 0),
                    area_no: ev_tab.get_int(i, 6, -1),
                    char_nos,
                });
            }
        }

        if let Some(btn_tab) = Self::load_table(vfs, &button_cfg) {
            db.ui.parse_buttons(&btn_tab);
        }
        if let Some(bex_tab) = Self::load_table(vfs, "buttonex") {
            db.ui.parse_button_ex(&bex_tab);
        }
        if let Some(bl_tab) = Self::load_table(vfs, "buttonlanguage") {
            db.ui.parse_button_language(&bl_tab);
        }
        if let Some(cs_tab) = Self::load_table(vfs, "configstring") {
            db.ui.parse_config_strings(&cs_tab);
        }
        if let Some(pn_tab) = Self::load_table(vfs, "playername") {
            db.ui.parse_player_name(&pn_tab, vfs);
        }
        if let Some(insta_tab) = Self::load_table(vfs, "instagraminfo") {
            let cap_col = if insta_tab.col_count() >= 6 && insta_tab.is_string_col(5) {
                5
            } else {
                4
            };
            for r in 0..insta_tab.row_count() {
                let post_id = insta_tab.get_string(r, 1, "").trim().to_owned();
                if !post_id.is_empty() {
                    let post_type = insta_tab.get_int(r, 0, 0);
                    let raw_char = insta_tab.get_int(r, 2, 1);
                    // Raw heroine ID in instagraminfo.dat is 1-based (1=Yui, 2=Himari, 3=Mio),
                    // matching ConstagramMenu.spm frames (pat 1=Yui, 2=Himari, 3=Mio) and
                    // ExtraModeTabButton.spm anims (0=Yui, 1=Himari, 2=Mio).
                    let char_id = (raw_char - 1).max(0);
                    let is_story = post_type != 0 || post_id.to_ascii_lowercase().starts_with("cs");
                    db.insta_posts.push(InstaPostDef {
                        char_id,
                        is_story,
                        post_id,
                        post_type,
                        anim_idx: insta_tab.get_int(r, 3, 0),
                        caption: insta_tab.get_string(r, cap_col, ""),
                    });
                }
            }
        }
        if let Some(vt_tab) = Self::load_table(vfs, "voicetab") {
            for r in 0..vt_tab.row_count() {
                db.voice_tabs.push(VoiceTabDef {
                    anim_normal: vt_tab.get_int(r, 0, -1),
                    anim_unknown: vt_tab.get_int(r, 1, -1),
                    sys_flg: vt_tab.get_int(r, 2, -1),
                    char_idx: vt_tab.get_int(r, 3, 0),
                });
            }
        }
        if let Some(sv_tab) = Self::load_table(vfs, "systemvoice") {
            for r in 0..sv_tab.row_count() {
                db.system_voices.push(SystemVoiceDef {
                    char_no: sv_tab.get_int(r, 0, -1),
                    voice_no: sv_tab.get_int(r, 1, -1),
                });
            }
        }
        if let Some(im_tab) = Self::load_table(vfs, "instamode") {
            for r in 0..im_tab.row_count() {
                let id = im_tab.get_string(r, 0, "").trim().to_owned();
                if !id.is_empty() {
                    db.insta_mode_ids.push(id);
                }
            }
        }
        if let Some(cbg_tab) = Self::load_table(vfs, "constamodebg") {
            if cbg_tab.row_count() > 0 {
                db.consta_mode_bg_vis = cbg_tab.get_int(0, 0, -1);
            }
        }
        if let Some(pi_tab) = Self::load_table(vfs, "produceinfo") {
            for r in 0..pi_tab.row_count() {
                let mut outcome_items = [-1i32; 6];
                for (i, slot) in outcome_items.iter_mut().enumerate() {
                    if 6 + i < pi_tab.col_count() {
                        *slot = pi_tab.get_int(r, 6 + i, -1);
                    }
                }
                db.produce_infos.push(ProduceInfoDef {
                    title: pi_tab.get_string(r, 0, ""),
                    char_no: pi_tab.get_int(r, 1, 0),
                    mode_type: pi_tab.get_int(r, 2, 0),
                    intro_item_idx: pi_tab.get_int(r, 3, -1),
                    recovery_item_idx: pi_tab.get_int(r, 5, -1),
                    outcome_items,
                });
            }
        }
        if let Some(pit_tab) = Self::load_table(vfs, "produceitem") {
            for r in 0..pit_tab.row_count() {
                db.produce_items.push(ProduceItemDef {
                    stand_no: pit_tab.get_int(r, 0, -1),
                    message: pit_tab.get_string(r, 1, ""),
                    voice_file: pit_tab.get_string(r, 2, ""),
                    love_delta: pit_tab.get_int(r, 3, 0),
                    follow_delta: pit_tab.get_int(r, 4, 0),
                });
            }
        }
        if let Some(psi_tab) = Self::load_table(vfs, "produceselectitem") {
            for r in 0..psi_tab.row_count() {
                let mut arr: [ProduceChoiceDef; 3] = Default::default();
                for k in 0..3 {
                    let base = k * 3;
                    if base + 2 < psi_tab.col_count() {
                        arr[k] = ProduceChoiceDef {
                            label: psi_tab.get_string(r, base, ""),
                            image_id: psi_tab.get_string(r, base + 1, ""),
                            item_idx: psi_tab.get_int(r, base + 2, -1),
                            touch_pos_idx: -1,
                        };
                    }
                }
                db.produce_select_items.push(arr);
            }
        }
        if let Some(pti_tab) = Self::load_table(vfs, "producetouchitem") {
            for r in 0..pti_tab.row_count() {
                let mut arr: [ProduceChoiceDef; 3] = Default::default();
                for k in 0..3 {
                    let base = k * 4;
                    if base + 3 < pti_tab.col_count() {
                        arr[k] = ProduceChoiceDef {
                            label: pti_tab.get_string(r, base, ""),
                            image_id: pti_tab.get_string(r, base + 1, ""),
                            item_idx: pti_tab.get_int(r, base + 2, -1),
                            touch_pos_idx: pti_tab.get_int(r, base + 3, -1),
                        };
                    }
                }
                db.produce_touch_items.push(arr);
            }
        }
        db.load_language_tables(vfs);
        db.ui.resolve_lang_strings(&db.lang_strings);
        if !db.lang_strings.is_empty() {
            let resolve_at = |s: &mut String, map: &HashMap<String, String>| {
                if let Some(k) = s.trim().strip_prefix('@') {
                    if let Some(v) = map
                        .get(k)
                        .or_else(|| k.strip_prefix('L').and_then(|sub| map.get(sub)))
                    {
                        *s = v.clone();
                    }
                }
            };
            for ch in &mut db.chars {
                resolve_at(&mut ch.name, &db.lang_strings);
            }
            for bgm in &mut db.bgms {
                resolve_at(&mut bgm.title, &db.lang_strings);
            }
            for post in &mut db.insta_posts {
                resolve_at(&mut post.caption, &db.lang_strings);
            }
            for pinfo in &mut db.produce_infos {
                resolve_at(&mut pinfo.title, &db.lang_strings);
            }
            for pitem in &mut db.produce_items {
                resolve_at(&mut pitem.message, &db.lang_strings);
            }
            for row in &mut db.produce_select_items {
                for c in row {
                    resolve_at(&mut c.label, &db.lang_strings);
                }
            }
            for row in &mut db.produce_touch_items {
                for c in row {
                    resolve_at(&mut c.label, &db.lang_strings);
                }
            }
        }
        if let Some(fr_tab) = Self::load_table(vfs, &font_res_cfg) {
            db.ui.parse_font_resources(&fr_tab, vfs);
        } else {
            // Still discover any loose/packed TTF/TTC/OTF font files even if fontresource.dat is absent
            let empty = DatTable {
                col_types: Vec::new(),
                rows: Vec::new(),
                detected_encoding: TextEncoding::Auto,
            };
            db.ui.parse_font_resources(&empty, vfs);
        }

        if let Some(wp_tab) = Self::load_table(vfs, &menu_wp_cfg) {
            for r in 0..wp_tab.row_count() {
                db.ui
                    .menu_wallpapers
                    .push(wp_tab.get_string(r, 0, "").trim().to_owned());
            }
        }
        if let Some(se_tab) = Self::load_table(vfs, &sys_se_cfg) {
            let str_col = if se_tab.col_count() >= 4 { 3 } else { 0 };
            for r in 0..se_tab.row_count() {
                db.ui
                    .system_se_files
                    .push(se_tab.get_string(r, str_col, "").trim().to_owned());
            }
        }
        if let Some(sv_tab) = Self::load_table(vfs, &sys_voice_cfg) {
            for r in 0..sv_tab.row_count() {
                db.system_voice_files
                    .push(sv_tab.get_string(r, 0, "").trim().to_owned());
            }
        }
        if let Some(cg_tab) = Self::load_table(vfs, &cg_mode_cfg) {
            for r in 0..cg_tab.row_count() {
                let tab_id = cg_tab.get_int(r, 0, 0);
                let sys_flg = cg_tab.get_int(r, 1, -1);
                let mut vis_list = Vec::new();
                for c in 2..cg_tab.col_count() {
                    if cg_tab.is_int_col(c) {
                        let v = cg_tab.get_int(r, c, -1);
                        if v >= 0 {
                            vis_list.push(v);
                        }
                    }
                }
                if let Some(&vis0) = vis_list.first() {
                    db.cg_mode_entries.push((tab_id, vis0));
                    db.cg_mode_full.push(CgModeEntry {
                        tab_id,
                        sys_flg,
                        visual_nos: vis_list,
                    });
                }
            }
        }
        if let Some(rm_tab) = Self::load_table(vfs, &replay_mode_cfg) {
            for r in 0..rm_tab.row_count() {
                let tab_id = rm_tab.get_int(r, 0, 0);
                let sys_flg = rm_tab.get_int(r, 1, -1);
                let replay_no = rm_tab.get_int(r, 2, -1);
                if replay_no >= 0 {
                    db.replay_mode_entries.push(ReplayModeEntry {
                        tab_id,
                        sys_flg,
                        replay_no,
                    });
                }
            }
        }
        if let Some(mus_tab) = Self::load_table(vfs, &music_mode_cfg) {
            for r in 0..mus_tab.row_count() {
                let bgm_no = mus_tab.get_int(r, 1, -1);
                if bgm_no >= 0 {
                    db.music_mode_bgms.push(bgm_no);
                }
            }
        }

        db
    }

    /// Parse localized `.lngt` files (`Config.pac/config_button_*.lngt`, `Language.pac/nexas_*.lngt`),
    /// prioritizing the active `vfs.ui_language()` before falling back to Japanese.
    fn load_language_tables(&mut self, vfs: &NexasVfs) {
        let mut lngt_files = vfs.list_files_with_ext(".lngt");
        if lngt_files.is_empty() {
            return;
        }
        let ui_lang = vfs.ui_language();
        let lang_rank = |name: &str| -> u8 {
            let low = to_lower_ascii(name);
            let preferred = match ui_lang {
                LANGUAGE_EN => low.contains("english"),
                LANGUAGE_CN_CN => low.contains("schinese") || low.contains("chinese"),
                LANGUAGE_CN_TW => low.contains("tchinese"),
                _ => low.contains("japanese"),
            };
            if preferred {
                0
            } else if low.contains("japanese") {
                1
            } else {
                2
            }
        };
        lngt_files.sort_by(|a, b| lang_rank(a).cmp(&lang_rank(b)).then_with(|| a.cmp(b)));
        for fname in lngt_files {
            let Some(nb) = vfs.read_exact(&fname) else {
                continue;
            };
            let text = decode_bytes(&nb.data, TextEncoding::Utf8, false);
            for line in text.lines() {
                let l = line.trim();
                if l.is_empty() || l.starts_with("//") {
                    continue;
                }
                let Some(colon) = l.find(':') else {
                    continue;
                };
                let key = l[..colon].trim();
                if key.is_empty() || key.contains(' ') {
                    continue;
                }
                let rhs = l[colon + 1..].trim();
                if let (Some(q1), Some(q2)) = (rhs.find('"'), rhs.rfind('"')) {
                    if q2 > q1 {
                        let raw_val = &rhs[q1 + 1..q2];
                        let val = raw_val.replace("\\n", "\n").replace("\\\"", "\"");
                        self.lang_strings.entry(key.to_owned()).or_insert(val);
                    }
                }
            }
        }
    }

    pub fn char_color_argb(&self, char_no: i32, color_override: i32) -> u32 {
        let idx = if color_override > 0 {
            color_override
        } else if char_no >= 0 {
            self.chars
                .get(char_no as usize)
                .map(|c| c.font_color_idx)
                .unwrap_or(-1)
        } else {
            -1
        };
        if idx >= 0 {
            if let Some(fc) = self.font_colors.get(idx as usize) {
                return 0xFF000000
                    | ((fc.r as u32) << 16)
                    | ((fc.g as u32) << 8)
                    | (fc.b as u32);
            }
        }
        0xFFFFFFFF
    }

    pub fn get_stand_pos(&self, slot: i32) -> StandPosDef {
        if slot >= 0 {
            if let Some(&sp) = self.stand_positions.get(slot as usize) {
                return sp;
            }
        }
        StandPosDef {
            x: self.screen_width / 2,
            y: self.screen_height,
            flag: 0,
        }
    }

    fn compute_center_stand_slot(&self) -> i32 {
        let cx = self.screen_width / 2;
        let mut best_slot = 0i32;
        let mut best_dist = i32::MAX;
        for (i, sp) in self.stand_positions.iter().enumerate() {
            let d = (sp.x - cx).abs();
            if d < best_dist {
                best_dist = d;
                best_slot = i as i32;
            }
        }
        best_slot
    }

    fn parse_system_metadata(&mut self, sys: &DatTable) -> Option<usize> {
        let num_cols = sys.col_count();
        self.exe_file_name = sys.get_string(0, 0, "").trim().to_owned();
        if !self.exe_file_name.is_empty() {
            self.game_title = self.exe_file_name.clone();
        }

        let mut end_init_str = 0usize;
        let mut last_exe_col: Option<usize> = None;
        while end_init_str < num_cols && sys.is_string_col(end_init_str) {
            let val = sys.get_string(0, end_init_str, "").trim().to_owned();
            if to_lower_ascii(&val).ends_with(".exe") {
                last_exe_col = Some(end_init_str);
            }
            end_init_str += 1;
        }
        let win_name_col = last_exe_col.map(|c| c + 2).unwrap_or(2);
        if win_name_col < end_init_str {
            let wt = sys.get_string(0, win_name_col, "").trim().to_owned();
            if !wt.is_empty() {
                self.game_title = wt;
            }
        }

        let mut protect_str_col = end_init_str;
        while protect_str_col < num_cols && !sys.is_string_col(protect_str_col) {
            protect_str_col += 1;
        }
        if protect_str_col >= num_cols {
            protect_str_col = end_init_str.saturating_sub(1);
        }

        let script_pairs_col = Self::find_entry_script_pairs_start(sys, protect_str_col + 1);
        if let Some(spc) = script_pairs_col {
            self.boot_script = sys.get_string(0, spc, "");
            self.boot_bank = sys.get_int(0, spc + 1, 0);
            self.exit_script = sys.get_string(0, spc + 2, "");
            self.exit_bank = sys.get_int(0, spc + 3, 1);
            self.config_script = sys.get_string(0, spc + 4, "");
            self.config_bank = sys.get_int(0, spc + 5, 2);
            self.hide_window_script = sys.get_string(0, spc + 6, "");
            self.hide_window_bank = sys.get_int(0, spc + 7, 3);
            self.show_window_script = sys.get_string(0, spc + 8, "");
            self.show_window_bank = sys.get_int(0, spc + 9, 4);
            self.return_title_script = sys.get_string(0, spc + 10, "");
            self.return_title_bank = sys.get_int(0, spc + 11, 0);
            self.replay_mode_script = sys.get_string(0, spc + 12, "");
            self.replay_mode_bank = sys.get_int(0, spc + 13, 0);
            self.event_mode_script = sys.get_string(0, spc + 14, "");
            self.event_mode_bank = sys.get_int(0, spc + 15, 0);
            if spc + 17 < num_cols && sys.is_string_col(spc + 16) && sys.is_int_col(spc + 17) {
                self.script_jump_script = sys.get_string(0, spc + 16, "");
                self.script_jump_bank = sys.get_int(0, spc + 17, 0);
            }
        }

        let res_scan_start = protect_str_col + 10;
        let res_scan_end = script_pairs_col
            .filter(|&s| s > res_scan_start + 3)
            .map(|s| s - 3)
            .unwrap_or_else(|| (protect_str_col + 40).min(num_cols.saturating_sub(3)));
        for c in res_scan_start..res_scan_end {
            if sys.is_int_col(c)
                && sys.is_int_col(c + 1)
                && sys.is_int_col(c + 2)
                && sys.is_int_col(c + 3)
            {
                let w = sys.get_int(0, c, 0);
                let h = sys.get_int(0, c + 1, 0);
                let bw = sys.get_int(0, c + 2, 0);
                let bh = sys.get_int(0, c + 3, 0);
                if (160..=16384).contains(&w)
                    && (120..=16384).contains(&h)
                    && bw >= w
                    && bh >= h
                {
                    self.screen_width = w;
                    self.screen_height = h;
                    // Anchor stand_add_y backward from the initial camera defaults
                    // (zoom_x=100, zoom_y=100, zoom_cx=w/2, zoom_cy=h/2), which sit at
                    // stand_add_y_col + 14..+17 across BOTH legacy (Aonatsu, without
                    // 初回起動時画面サイズ) and modern (Seifuku/Nekura) system.dat schemas.
                    let mut stand_base: Option<usize> = None;
                    let cam_end = res_scan_end.min(num_cols.saturating_sub(4));
                    for k in (c + 24)..cam_end {
                        if sys.is_int_col(k)
                            && sys.is_int_col(k + 1)
                            && sys.is_int_col(k + 2)
                            && sys.is_int_col(k + 3)
                            && sys.get_int(0, k, 0) == 100
                            && sys.get_int(0, k + 1, 0) == 100
                            && sys.get_int(0, k + 2, 0) == w / 2
                            && sys.get_int(0, k + 3, 0) == h / 2
                            && k >= c + 14
                        {
                            stand_base = Some(k - 14);
                            break;
                        }
                    }
                    if let Some(sb) = stand_base {
                        self.stand_add_y = sys.get_int(0, sb, 0);
                        self.stand_zoom_center_y = sys.get_int(0, sb + 1, 0);
                        self.stand_rotate_center_y = sys.get_int(0, sb + 2, 0);
                        let bmin = sys.get_int(0, sb + 3, 200);
                        let bmax = sys.get_int(0, sb + 4, 800);
                        let bhalf = sys.get_int(0, sb + 5, 6);
                        let bclose = sys.get_int(0, sb + 6, 5);
                        if bmin > 0 && bmax >= bmin {
                            self.stand_blink_min = bmin;
                            self.stand_blink_max = bmax;
                        }
                        if bhalf > 0 {
                            self.stand_blink_half = bhalf;
                        }
                        if bclose > 0 {
                            self.stand_blink_close = bclose;
                        }
                        if sb + 11 < num_cols && sys.is_int_col(sb + 11) {
                            self.link_stand_to_face = sys.get_int(0, sb + 11, 1) != 0;
                        }
                    } else if c + 24 < res_scan_end {
                        let cand = sys.get_int(0, c + 22, 0);
                        if cand.abs() < h / 2 {
                            self.stand_add_y = cand;
                        }
                        self.stand_zoom_center_y = sys.get_int(0, c + 23, 0);
                        self.stand_rotate_center_y = sys.get_int(0, c + 24, 0);
                    }
                    break;
                }
            }
        }
        script_pairs_col
    }

    fn find_entry_script_pairs_start(sys: &DatTable, search_from: usize) -> Option<usize> {
        let num_cols = sys.col_count();
        for c in search_from.max(1)..num_cols.saturating_sub(15) {
            if !sys.is_int_col(c - 1) {
                continue;
            }
            if (0..8).all(|p| sys.is_string_col(c + p * 2) && sys.is_int_col(c + p * 2 + 1)) {
                return Some(c);
            }
        }
        None
    }

    fn find_config_filename_block_start(sys: &DatTable) -> Option<usize> {
        let num_cols = sys.col_count();
        let mut start = 0;
        while start < num_cols && sys.is_string_col(start) {
            start += 1;
        }
        let mut c = start;
        while c + 20 < num_cols {
            if !sys.is_string_col(c) {
                c += 1;
                continue;
            }
            let mut run = 0;
            while c + run < num_cols && sys.is_string_col(c + run) {
                run += 1;
            }
            if run >= 20 {
                return Some(c);
            }
            c += run;
        }
        None
    }

    fn is_font_color_schema(t: &DatTable) -> bool {
        if t.col_count() != 5 {
            return false;
        }
        if !t.is_string_col(0)
            || !t.is_string_col(1)
            || !t.is_int_col(2)
            || !t.is_int_col(3)
            || !t.is_int_col(4)
        {
            return false;
        }
        if t.row_count() > 0 {
            let r = t.get_int(0, 2, -1);
            let g = t.get_int(0, 3, -1);
            let b = t.get_int(0, 4, -1);
            return (0..=255).contains(&r)
                && (0..=255).contains(&g)
                && (0..=255).contains(&b);
        }
        true
    }

    fn resolve_font_color_table(vfs: &NexasVfs, candidates: &[String]) -> Option<DatTable> {
        if let Some(t) = Self::load_table(vfs, "fontcolor") {
            if Self::is_font_color_schema(&t) {
                return Some(t);
            }
        }
        for c in candidates {
            if let Some(t) = Self::load_table(vfs, c) {
                if Self::is_font_color_schema(&t) {
                    return Some(t);
                }
            }
        }
        None
    }

    fn resolve_event_table(vfs: &NexasVfs, candidates: &[String]) -> Option<DatTable> {
        if let Some(t) = Self::load_table(vfs, "event") {
            if t.col_count() >= 6 && t.is_string_col(4) && t.is_int_col(5) {
                return Some(t);
            }
        }
        for c in candidates {
            if to_lower_ascii(c).contains("event") {
                if let Some(t) = Self::load_table(vfs, c) {
                    if t.col_count() >= 6 && t.is_string_col(4) && t.is_int_col(5) {
                        return Some(t);
                    }
                }
            }
        }
        None
    }
}

pub fn inspect_game_folder<P: AsRef<std::path::Path>>(path: P) -> GameFolderInfo {
    let Ok(vfs) = NexasVfs::open(path, TextEncoding::Auto) else {
        return GameFolderInfo {
            valid: false,
            title: String::new(),
            screen_width: 0,
            screen_height: 0,
            is_utf8: false,
            detected_encoding: TextEncoding::Auto,
            pac_count: 0,
            total_entries: 0,
        };
    };
    let valid = vfs.exists("system.dat") || vfs.exists("system.datu8");
    if !valid {
        return GameFolderInfo {
            valid: false,
            title: vfs.root_dir_name().to_owned(),
            screen_width: 0,
            screen_height: 0,
            is_utf8: vfs.uses_u8_format,
            detected_encoding: TextEncoding::Auto,
            pac_count: vfs.pac_count(),
            total_entries: vfs.entry_count(),
        };
    }
    let db = GameDatabase::load_all(&vfs);
    GameFolderInfo {
        valid: true,
        title: db.game_title,
        screen_width: db.screen_width,
        screen_height: db.screen_height,
        is_utf8: vfs.uses_u8_format,
        detected_encoding: db.detected_encoding,
        pac_count: vfs.pac_count(),
        total_entries: vfs.entry_count(),
    }
}
