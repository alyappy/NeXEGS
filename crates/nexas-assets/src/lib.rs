pub mod dat_table;
pub mod database;
pub mod encoding;
pub mod error;
pub mod message;
pub mod pac;
pub mod rule_mask;
pub mod spm;
pub mod ui_config;
pub mod vfs;

pub use dat_table::{DatCell, DatTable};
pub use database::{
    inspect_game_folder, BgmDef, CgModeEntry, CharDef, EventDef, FontColorDef, GameDatabase,
    InstaPostDef, ProduceChoiceDef, ProduceInfoDef, ProduceItemDef, ReplayModeEntry, StandDef,
    StandPosDef, SystemVoiceDef, VisualDef, VoiceTabDef,
};
pub use encoding::{
    decode_bytes, detect_table_encoding, encode_bytes, fnv1a_lower_hash, strip_extension,
    strip_path, to_lower_ascii, TextEncoding,
};
pub use error::{AssetError, Result};
pub use message::{
    append_message_segment, clean_inline, clean_inline_with_names, format_message,
    format_message_with_names, is_kinsoku_head_prohibited, is_opening_quote, MsgToken,
    MsgTokenKind, ParsedMessage,
};
pub use pac::{PacArchive, PacEntry};
pub use rule_mask::RuleMask;
pub use spm::{SpmAnim, SpmAnimFrame, SpmBounds, SpmLayer, SpmModel, SpmPattern};
pub use ui_config::{
    AdvSampleConfig, ConfigStringPos, ExtraModeConfig, FontSpec, NativePlayerNameConfig,
    NativeUiConfig, UiButtonDef, UiButtonExDef, UiButtonLangDef, UiSpmKind,
};
pub use vfs::{
    GameFolderInfo, MovieLocator, NamedBytes, NexasVfs, LANGUAGE_CN_CN, LANGUAGE_CN_TW,
    LANGUAGE_EN, LANGUAGE_JP, LANGUAGE_NONE,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_multi_encoding_detection() {
        let sjis_samples: Vec<Vec<u8>> = vec![
            encoding_rs::SHIFT_JIS.encode("おはようございます。今日はいい天気ですね。").0.into_owned(),
            encoding_rs::SHIFT_JIS.encode("制服カノジョ、スタート！").0.into_owned(),
        ];
        let sjis_refs: Vec<&[u8]> = sjis_samples.iter().map(|v| v.as_slice()).collect();
        assert_eq!(
            detect_table_encoding(&sjis_refs, TextEncoding::Auto, false),
            TextEncoding::ShiftJis
        );

        let gbk_samples: Vec<Vec<u8>> = vec![
            encoding_rs::GBK.encode("早上好，今天天气真不错，我们一起去学校吧。").0.into_owned(),
            encoding_rs::GBK.encode("中文汉化补丁测试文本。").0.into_owned(),
        ];
        let gbk_refs: Vec<&[u8]> = gbk_samples.iter().map(|v| v.as_slice()).collect();
        assert_eq!(
            detect_table_encoding(&gbk_refs, TextEncoding::Auto, false),
            TextEncoding::Gbk
        );

        let kr_samples: Vec<Vec<u8>> = vec![
            encoding_rs::EUC_KR.encode("안녕하세요. 오늘 날씨가 정말 좋네요.").0.into_owned(),
            encoding_rs::EUC_KR.encode("한국어 패치 테스트입니다.").0.into_owned(),
        ];
        let kr_refs: Vec<&[u8]> = kr_samples.iter().map(|v| v.as_slice()).collect();
        assert_eq!(
            detect_table_encoding(&kr_refs, TextEncoding::Auto, false),
            TextEncoding::Cp949
        );

        let utf8_samples: &[&[u8]] = &[
            "Selamat pagi! こんにちは世界".as_bytes(),
            "ネクラなクラスメイトが俺の胃袋を掴んで離してくれない".as_bytes(),
        ];
        assert_eq!(
            detect_table_encoding(utf8_samples, TextEncoding::Auto, true),
            TextEncoding::Utf8
        );
    }

    #[test]
    fn test_player_name_substitution() {
        let empty = [String::new(), String::new(), String::new()];
        // Uninitialized player_names falls back cleanly to script fallback string
        let fallback = format_message_with_names(
            "Serika",
            "「Jadi, ada urusan apa @*name@01@Itsuki@*@ denganku?」",
            &empty,
            &[false, false, false],
        );
        assert_eq!(fallback.text, "「Jadi, ada urusan apa Itsuki denganku?」");

        // Active player_names ALWAYS substitutes both @*name@ and @u00/@u01/@u02
        let names = ["Lya".to_owned(), "Thirex".to_owned(), "Aries".to_owned()];
        let active = format_message_with_names(
            "Serika",
            "「Jadi, ada urusan apa @*name@01@Itsuki@*@ (@u00 @u01 / @u02) denganku?」",
            &names,
            &[false, false, false],
        );
        assert_eq!(
            active.text,
            "「Jadi, ada urusan apa Thirex (Lya Thirex / Aries) denganku?」"
        );
    }

    #[test]
    fn test_inline_message_tags_complete() {
        let parsed = format_message(
            "Serika",
            "@v09010001「Halo@n@t0085@hSERIKA_A0201FM0085@r漢字@かんじ@テスト@k@d@b1akhir」",
        );
        assert_eq!(parsed.voice_id, "09010001");
        assert_eq!(parsed.text, "「Halo\n漢字テストakhir」");
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::Newline));
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::PauseMs && t.pause_ms == 850));
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::StandExpr && t.text == "SERIKA_A0201FM0085"));
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::Ruby && t.text == "漢字" && t.ruby == "かんじ"));
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::WaitClick));
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::InstantOn));
        assert!(parsed.tokens.iter().any(|t| t.kind == MsgTokenKind::BoldToggle && t.pause_ms == 1));
    }

    #[test]
    fn test_player_name_macro_and_lime_k_wait() {
        let names = ["Lya".to_owned(), "Thirex".to_owned(), "Aries".to_owned()];
        // Even when changed==[false;3] (e.g. player entered or kept patched defaults matching Update3.pac),
        // @*name@00@Fallback@*@ MUST substitute active player_names rather than falling back to Itsuki/Sakahashi.
        let m1 = format_message_with_names(
            "@*name@01@Itsuki@*@",
            "Halo @*name@00@Sakahashi@*@-kun dan @*name@01@Itsuki@*@-kun!",
            &names,
            &[false; 3],
        );
        assert_eq!(m1.speaker, "Thirex");
        assert_eq!(m1.text, "Halo Lya-kun dan Thirex-kun!");

        // LIME phonechat uses `@d ... @k`: trailing `@k` MUST wait for click (`no_wait == false`),
        // whereas `@e` suppresses click wait (`no_wait == true`).
        let lime = format_message_with_names("Yui", "@d@v09080084「Boleh kan?」@k", &names, &[false; 3]);
        assert!(lime.has_d_tag);
        assert!(!lime.no_wait, "trailing @k must wait for click (not skip all LIME bubbles!)");
        let end_no_wait = format_message_with_names("Yui", "Continue immediately@e", &names, &[false; 3]);
        assert!(end_no_wait.auto_advance_on_end, "@e must trigger auto-advance after reveal");
        assert!(!end_no_wait.no_wait, "@e must not skip line on frame 0");
    }

    #[test]
    fn test_real_vns_if_present() {
        let Ok(root) = std::env::var("NEXAS_TEST_GAMES_DIR") else {
            return;
        };
        let root_path = Path::new(&root);
        let games = [
            ("Ai Kiss", 1280, 720, false),
            ("Aonatsu", 1280, 720, false),
            ("経験ゼロなクラスメイトπ", 1920, 1080, false),
            ("AQUARIUM", 1920, 1080, false),
            ("制服カノジョ", 1920, 1080, false),
            ("制服カノジョまよいごエンゲージ", 1920, 1080, false),
            ("制服カノジョ2", 1920, 1080, false),
            ("制服カノジョ2.5", 1920, 1080, false),
            ("Nekura na Classmate ga Ore no Ibukuro o Tsukande Hanashite Kurenai", 1920, 1080, true),
        ];
        for (folder, exp_w, exp_h, exp_u8) in games {
            let full = root_path.join(folder);
            if !full.exists() {
                continue;
            }
            let dir = full.to_string_lossy();
            let vfs = NexasVfs::open(&full, TextEncoding::Auto).expect("open VFS");
            assert_eq!(vfs.uses_u8_format, exp_u8, "u8 mismatch for {dir}");
            let db = GameDatabase::load_all(&vfs);
            assert_eq!(db.screen_width, exp_w, "width mismatch for {dir}");
            assert_eq!(db.screen_height, exp_h, "height mismatch for {dir}");
            assert!(!db.visuals.is_empty(), "visuals empty for {dir}");
            assert!(!db.stands.is_empty(), "stands empty for {dir}");
            assert!(!db.bgms.is_empty(), "bgms empty for {dir}");
            assert!(!db.ui.bundled_fonts.is_empty(), "fonts empty for {dir}");
            assert!(
                !db.ui.mouse_cursor_spm_file.is_empty() && db.ui.mouse_cursor_anim_no >= 0,
                "cursor missing for {dir}"
            );
            if folder.ends_with("2.5") {
                assert_eq!(
                    db.ui.player_name.defaults,
                    ["板橋", "樹", "おひつじ座"],
                    "@LMSG_PLAYERNAME_* must resolve cleanly from .lngt in Seifuku 2.5"
                );
            }
            if folder == "制服カノジョ" {
                assert_eq!(
                    db.ui.get_message_font(3).height,
                    db.ui.msg_fonts[2].height,
                    "get_message_font(3) must honor system.dat / Update*.pac font height"
                );
                assert!(!db.insta_posts.is_empty(), "instagraminfo.dat must load");
                assert!(!db.ui.config_strings.is_empty(), "configstring.dat must load");
                assert_eq!(db.ui.extra_mode.cg_cols, 3);
                assert_eq!(db.ui.extra_mode.cg_rows, 3);
                assert_eq!(db.ui.info_msg_color, 0xFF00FF00);
                assert_eq!(db.ui.info_msg_frame_color, 0xFF000040);
                let mio_post = db.insta_posts.iter().find(|p| p.post_id == "cfb004").expect("cfb004");
                assert_eq!(mio_post.char_id, 2, "cfb004 must belong to Mio (char_id 2)");
            }
            if folder == "Ai Kiss" {
                assert_eq!(db.ui.extra_mode.cg_cols, 4);
                assert_eq!(db.ui.extra_mode.cg_rows, 4);
                assert_eq!(db.ui.extra_mode.cg_start_x, 303);
                assert_eq!(db.ui.extra_mode.cg_start_y, 64);
                assert_eq!(db.ui.extra_mode.music_cols, 2);
                assert_eq!(db.ui.extra_mode.music_rows, 10);
                assert_eq!(db.ui.extra_mode.replay_cols, 4);
                assert_eq!(db.ui.extra_mode.replay_rows, 2);
                assert_eq!(db.ui.sound_bar_x, 422);
                assert!(!db.replay_mode_entries.is_empty(), "Ai Kiss replaymode.dat must load");
            }
            if folder == "Aonatsu" {
                assert_eq!(
                    db.ui.help_chip_anims[0], 139,
                    "Aonatsu HelpChip 9-slice must start at Interface.spm#139 (not 140)"
                );
            }
            if folder == "経験ゼロなクラスメイトπ" {
                assert_eq!(db.ui.msg_win_y, 754, "KeikenZero 2021 delta=45 msg_win_y");
                assert_eq!(db.ui.msg_text_x, 510, "KeikenZero 2021 delta=45 msg_text_x");
                assert_eq!(db.ui.msg_text_width, 1095, "KeikenZero 2021 delta=45 msg_text_width");
                assert_eq!(db.ui.face_x, 75, "KeikenZero 2021 delta=45 face_x");
                assert_eq!(db.ui.face_y, -105, "KeikenZero 2021 delta=45 face_y");
            }
            if folder == "AQUARIUM" {
                assert_eq!(db.ui.msg_win_y, 720, "AQUARIUM msg_win_y");
                assert!(db.ui.select_left_anim >= 0, "AQUARIUM select_left_anim");
            }
            if folder == "制服カノジョ2" {
                assert!(!db.produce_infos.is_empty(), "Seifuku 2 ProduceInfo.dat must load");
                assert!(!db.produce_items.is_empty(), "Seifuku 2 ProduceItem.dat must load");
            }
            assert!(
                db.ui.select_left_anim >= 0,
                "select_left_anim must be parsed for {dir}"
            );
            println!(
                "[OK] {} | {}x{} | enc={:?} | vis={} stand={} bgm={} primary_font={} cursor={}#{} ctrl_btns={} save_slots={}",
                db.game_title,
                db.screen_width,
                db.screen_height,
                db.detected_encoding,
                db.visuals.len(),
                db.stands.len(),
                db.bgms.len(),
                db.ui.primary_font_file,
                db.ui.mouse_cursor_spm_file,
                db.ui.mouse_cursor_anim_no,
                db.ui.control_bar_buttons.len(),
                db.ui.save_slot_buttons.len(),
            );
        }
    }
}
