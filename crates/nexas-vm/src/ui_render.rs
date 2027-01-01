use nexas_assets::{is_kinsoku_head_prohibited, MsgTokenKind, UiSpmKind};

use crate::font::FontSystem;
use crate::renderer::{BlendMode, WgpuRenderer};
use crate::scene::{InfoMsgKind, OverlayState, SaveToolMode, OBJATTR_NOFADE, OBJATTR_WINDOW};
use crate::vm::{zodiac_options, ConfigControlKind, NexasVm};

fn argb_to_rgba(argb: u32, alpha_mul: f32) -> [f32; 4] {
    [
        ((argb >> 16) & 0xFF) as f32 / 255.0,
        ((argb >> 8) & 0xFF) as f32 / 255.0,
        (argb & 0xFF) as f32 / 255.0,
        (((argb >> 24) & 0xFF) as f32 / 255.0) * alpha_mul,
    ]
}

impl WgpuRenderer {
    pub fn build_ui_batch(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        // 1. NOFADE objects & particle groups (excluding WINDOW)
        for obj in vm.objects.values() {
            if !obj.hidden && (obj.attr & OBJATTR_NOFADE) != 0 && (obj.attr & OBJATTR_WINDOW) == 0 {
                self.draw_scene_object(vm, obj, font, 0.0, 0.0);
            }
        }
        for grp in vm.object_groups.values() {
            if (grp.attr & OBJATTR_NOFADE) != 0 && (grp.attr & OBJATTR_WINDOW) == 0 {
                self.draw_object_group(grp, 0.0, 0.0);
            }
        }

        // 2. Native MessageWindow + NameWindow + Face + Dialogue Text OR Windowless Centered Text
        if !vm.message.window_hidden_by_user && vm.overlay == OverlayState::None {
            if vm.message.window_open {
                self.draw_native_message_window(vm, font);
            } else if vm.message.windowless_active {
                self.draw_windowless_message(vm, font);
            }
        }

        // 3. Native SelectMenu Choices (3-part SelectMenu.spm)
        if vm.waiting_choice && vm.overlay == OverlayState::None {
            self.draw_native_choices(vm, font);
        }

        // 4. OBJATTR_WINDOW objects & particle groups (drawn over message window)
        for obj in vm.objects.values() {
            if !obj.hidden && (obj.attr & OBJATTR_WINDOW) != 0 {
                self.draw_scene_object(vm, obj, font, 0.0, 0.0);
            }
        }
        for grp in vm.object_groups.values() {
            if (grp.attr & OBJATTR_WINDOW) != 0 {
                self.draw_object_group(grp, 0.0, 0.0);
            }
        }

        // 5. Native ControlBar, right-edge SaveBar, Auto/SkipModeBar, Produce HUD, and floating Constagram HUD icon
        if vm.overlay == OverlayState::None {
            if vm.produce_hud.visible {
                self.draw_produce_hud(vm, font);
            }
            if vm.auto_mode {
                self.draw_auto_skip_mode_bar(vm, true);
            } else if vm.skip_mode {
                self.draw_auto_skip_mode_bar(vm, false);
            } else if vm.control_bar_visible && vm.message.window_open {
                self.draw_native_control_bar(vm);
            }
            if vm.save_bar_visible && vm.message.window_open {
                self.draw_native_save_bar(vm, font);
            }
            self.draw_consta_hud_icon(vm);
        }

        // 6. Native Overlays (SystemMenu, SaveMenu, LoadMenu, BackLog, ConfigMenu, CheckWindow, MessageBox, ExtraMode, ConstagramMenu, PlayerNameMenu)
        if vm.overlay != OverlayState::None {
            self.draw_native_overlay(vm, font);
        }

        // 7. Bottom-left InfoMessage toast (system.dat info_msg_color / info_msg_frame_color / info_msg_font)
        if !vm.info_message.is_empty() && vm.info_message_timer_ms > 0.0 {
            self.draw_info_message_toast(vm, font);
        }

        // 8. Fixed-anchor 9-slice HelpChip hover tooltip (HelpChip.spm)
        if vm.persistent.config.show_help_chip && vm.hovered_help.is_some() {
            self.draw_help_chip(vm, font);
        }

        // 8b. Interactive 4-Way Radial Touch Hold-Drag Gesture HUD (matches Config -> TOUCH PANEL Flick cross.)
        if vm.touch_hold_hud.active {
            self.draw_touch_hold_hud(vm, font);
        }

        // 9. Mouse cursor sprite (MouseCursor.spm#0 or Interface.spm#148)
        if vm.cursor_visible && vm.persistent.config.cursor_mode {
            self.draw_native_cursor(vm);
        }
    }

    fn draw_info_message_toast(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let ui = &vm.db.ui;
        let sh = vm.db.screen_height as f32;
        let ispec = ui.info_msg_font;
        let px_h = ispec.height.clamp(16, 30) as f32;
        let px_w = if ispec.width > 0 { ispec.width.clamp(12, 30) as f32 } else { px_h };
        let cs = ispec.char_spacing as f32;
        let pad_x = 12.0f32;
        let bx = pad_x;
        let by = sh - px_h - 10.0;
        let alpha = (vm.info_message_timer_ms / 400.0).clamp(0.0, 1.0);

        let tcol_argb = match vm.info_message_kind {
            InfoMsgKind::Normal => ui.info_msg_color,
            InfoMsgKind::Special => ui.info_msg_special_color,
            InfoMsgKind::Error => ui.info_msg_error_color,
            InfoMsgKind::BgmTitle => ui.bgm_title_color,
        };
        let tcol = argb_to_rgba(tcol_argb, alpha);
        let out_col = if ((ui.info_msg_frame_color >> 24) & 0xFF) > 0 {
            Some(argb_to_rgba(ui.info_msg_frame_color, 0.96 * alpha))
        } else {
            Some([
                ispec.outline_r as f32 / 255.0,
                ispec.outline_g as f32 / 255.0,
                ispec.outline_b as f32 / 255.0,
                0.96 * alpha,
            ])
        };
        let outline_lvl = if ispec.outline >= 0 { ispec.outline.max(1) } else { 2 };
        let shadow_lvl = ispec.shadow.clamp(0, 2);
        let bold_lvl = if ispec.bold >= 0 { ispec.bold } else { 1 };
        self.draw_text_styled_wh(
            font,
            &vm.info_message,
            bx,
            by,
            px_w,
            px_h,
            cs,
            tcol,
            out_col,
            outline_lvl,
            shadow_lvl,
            bold_lvl,
            0,
        );
    }

    fn draw_produce_hud(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let sw = vm.db.screen_width as f32;
        let scale = (sw / 1920.0).max(0.5);
        let love = *vm.flags.get(&148).unwrap_or(&vm.produce_hud.love);
        let follow = *vm.flags.get(&149).unwrap_or(&vm.produce_hud.follow);
        let bx = sw - 540.0 * scale;
        let by = 22.0 * scale;
        let bw = 512.0 * scale;
        let bh = 54.0 * scale;
        self.batch.push_solid(bx, by, bw, bh, [0.06, 0.08, 0.14, 0.78]);
        let label = format!("LOVE {love}%   FOLLOW {follow}");
        self.draw_text_styled(
            font,
            &label,
            bx + 20.0 * scale,
            by + 13.0 * scale,
            26.0 * scale,
            0.5,
            [1.0, 0.85, 0.92, 1.0],
            Some([0.12, 0.05, 0.10, 0.95]),
            2,
            0,
            1,
            0,
        );
    }

    fn draw_windowless_message(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let ui = &vm.db.ui;
        let sw = vm.db.screen_width as f32;
        let sh = vm.db.screen_height as f32;
        let base_spec = ui.get_message_font(3);
        let px_h = base_spec.height.max(14) as f32;
        let px_w = if base_spec.width > 0 { base_spec.width as f32 } else { px_h };
        let cs = base_spec.char_spacing as f32;
        let line_step = px_h + (base_spec.line_spacing as f32 * 0.6).clamp(6.0, 16.0);
        let revealed = vm.message.revealed_chars.floor().max(0.0) as usize;
        let shown: String = vm.message.parsed.text.chars().take(revealed).collect();
        if shown.is_empty() {
            return;
        }
        let max_w = vm
            .message
            .custom_pos
            .map(|(_, _, w)| w)
            .unwrap_or(sw * 0.84);
        // Word-aware line split preserving explicit newlines
        let mut lines: Vec<String> = Vec::new();
        for raw_line in shown.split('\n') {
            let mut cur = String::new();
            let mut cur_w = 0.0f32;
            for word in raw_line.split_inclusive(' ') {
                let ww = font.measure_text_wh(word, px_w, px_h, cs);
                if !cur.is_empty() && cur_w + ww > max_w {
                    lines.push(cur.trim_end().to_owned());
                    cur = word.to_owned();
                    cur_w = ww;
                } else {
                    cur.push_str(word);
                    cur_w += ww;
                }
            }
            lines.push(cur);
        }
        let total_h = lines.len() as f32 * line_step;
        let start_y = vm
            .message
            .custom_pos
            .map(|(_, y, _)| y)
            .unwrap_or((sh - total_h) * 0.5);
        let outline_level = vm.config_opt("msg_outline", ui.default_font_outline.clamp(1, 2)).max(1);
        let shadow_level = vm.config_opt("msg_shadow", ui.default_font_shadow.clamp(0, 2));
        let bold_level = vm.config_opt("msg_bold", ui.default_font_bold.clamp(0, 2));
        let out_col = Some([0.0, 0.0, 0.0, 0.96]);
        for (i, line) in lines.iter().enumerate() {
            let lw = font.measure_text_wh(line, px_w, px_h, cs);
            let lx = vm
                .message
                .custom_pos
                .map(|(x, _, _)| x)
                .unwrap_or((sw - lw) * 0.5);
            self.draw_text_styled_wh(
                font,
                line,
                lx,
                start_y + i as f32 * line_step,
                px_w,
                px_h,
                cs,
                [1.0, 1.0, 1.0, 1.0],
                out_col,
                outline_level,
                shadow_level,
                bold_level,
                0,
            );
        }
    }

    fn draw_consta_hud_icon(&mut self, vm: &NexasVm) {
        let Some((cx, cy, cw, ch)) = vm.consta_icon_rect(self) else {
            return;
        };
        let spm = vm.db.ui.resolve_ui_spm(UiSpmKind::ConstaIcon);
        let unread = vm.consta_has_unread();
        let anim = if unread { 1 } else { 0 };
        let hov = vm.mouse_x >= cx && vm.mouse_x <= cx + cw && vm.mouse_y >= cy && vm.mouse_y <= cy + ch;
        let tint = if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] };
        let bb = self.get_spm(&spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
        self.draw_spm(
            &spm,
            anim,
            -1,
            vm.clock_ms as i64,
            true,
            cx - bb.left as f32,
            cy - bb.top as f32,
            1.0,
            1.0,
            0.0,
            0.0,
            0.0,
            tint,
            [0.0; 4],
            None,
            false,
            false,
        );
    }

    fn draw_auto_skip_mode_bar(&mut self, vm: &NexasVm, is_auto: bool) {
        let ui = &vm.db.ui;
        let kind = if is_auto {
            UiSpmKind::AutoModeBar
        } else {
            UiSpmKind::SkipModeBar
        };
        let spm = ui.resolve_ui_spm(kind);
        let anim = if is_auto {
            ui.auto_mode_bar_anim
        } else {
            ui.skip_mode_bar_anim
        };
        let bx = if is_auto {
            ui.auto_mode_bar_x as f32
        } else {
            ui.skip_mode_bar_x as f32
        };
        if anim >= 0 {
            let b = self.get_spm(&spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
            if b.width() > 0 {
                self.draw_spm(
                    &spm,
                    anim,
                    -1,
                    0,
                    true,
                    bx,
                    0.0,
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    [1.0; 4],
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
            }
        }
    }

    fn draw_native_save_bar(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let ui = &vm.db.ui;
        let spm = ui.resolve_ui_spm(UiSpmKind::Save);
        let new_spm = ui.resolve_ui_spm(UiSpmKind::NewIcon);
        let (bar_x, btns) = vm.save_bar_rects(self);
        let sh = vm.db.screen_height as f32;
        // Save.spm[0] = SaveBar vertical background strip
        let bg_b = self.get_spm(&spm).map(|m| m.get_bounds(0, -1)).unwrap_or_default();
        if bg_b.width() > 0 && bg_b.height() > 0 {
            let sy = (sh / bg_b.height() as f32).max(1.0);
            self.draw_spm(&spm, 0, -1, 0, true, bar_x, 0.0, 1.0, sy, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
        }
        let mut hovered_slot_preview: Option<(usize, f32)> = None;
        for &(idx, rx, ry, rw, rh, anim_normal, anim_off, _) in &btns {
            let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
            let anim = if idx == 22 && !vm.save_bar_locked && anim_off >= 0 {
                anim_off
            } else if (1..=20).contains(&idx) && hov {
                2
            } else {
                anim_normal
            };
            if anim >= 0 {
                let bb = self.get_spm(&spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                let tint = if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] };
                self.draw_spm(&spm, anim, -1, 0, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
            }
            if (1..=20).contains(&idx) {
                let slot = vm.save_bar_scroll + (idx - 1);
                if hov {
                    hovered_slot_preview = Some((slot, ry));
                }
                let has = vm.saves.has_slot(slot);
                let lbl = format!("{}", slot + 1);
                let lw = font.measure_text(&lbl, 16.0, 0.5);
                let col = if has { [1.0, 0.95, 0.45, 1.0] } else { [0.85, 0.90, 0.96, 0.85] };
                self.draw_text(font, &lbl, rx + (rw - lw) * 0.5, ry + (rh - 16.0) * 0.5, 16.0, 0.5, col, Some([0.0, 0.0, 0.0, 0.85]), false);
            }
        }
        // Floating SaveInfo preview card to the left of SaveBar when hovering a slot (uses each VN's native Save.spm frame.)
        if let Some((slot, h_ry)) = hovered_slot_preview {
            let slot_b = if ui.save_slot_normal_anim >= 0 {
                self.get_spm(&spm).map(|m| m.get_bounds(ui.save_slot_normal_anim, -1)).unwrap_or_default()
            } else {
                Default::default()
            };
            let pw = if slot_b.width() > 160 { slot_b.width() as f32 } else { ui.save_slot_w.clamp(380, 620) as f32 };
            let ph = if slot_b.height() > 90 { slot_b.height() as f32 } else { ui.save_slot_h.clamp(120, 220) as f32 };
            let px = (bar_x - pw - 12.0).max(16.0);
            let py = (h_ry - ph * 0.35).clamp(16.0, (sh - ph - 16.0).max(16.0));
            if slot_b.width() > 0 && ui.save_slot_normal_anim >= 0 {
                self.draw_spm(&spm, ui.save_slot_normal_anim, -1, 0, true, px - slot_b.left as f32, py - slot_b.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
            } else {
                self.batch.push_solid(px - 2.0, py - 2.0, pw + 4.0, ph + 4.0, [0.12, 0.14, 0.20, 0.92]);
                self.batch.push_solid(px, py, pw, ph, [0.06, 0.08, 0.12, 0.94]);
            }
            let tx = px + ui.save_thumb_x.clamp(12, 120) as f32;
            let ty = py + ui.save_thumb_y.clamp(12, 80) as f32;
            let tw = ui.save_thumb_w.clamp(120, (pw * 0.48) as i32) as f32;
            let th = ui.save_thumb_h.clamp(68, (ph - 24.0) as i32) as f32;
            let msg_px = ui.save_msg_font.height.clamp(14, 24) as f32;
            let time_px = ui.save_time_font.height.clamp(13, 22) as f32;
            let msg_out_lvl = if ui.save_msg_font.outline == 0 { 0 } else { 1 };
            let msg_out_col = if msg_out_lvl > 0 { Some([0.0, 0.0, 0.0, 0.88]) } else { None };
            if let Some(meta) = vm.saves.get_slot_meta(slot) {
                if let Some((tex, _, _)) = self.get_or_load_save_thumb(&vm.saves, slot) {
                    self.batch.push_rect(tex, BlendMode::Alpha, tx, ty, tw, th, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                } else {
                    self.batch.push_solid(tx, ty, tw, th, [0.14, 0.18, 0.26, 0.92]);
                }
                if ui.save_thumb_frame_anim >= 0 {
                    let fb = self.get_spm(&spm).map(|m| m.get_bounds(ui.save_thumb_frame_anim, -1)).unwrap_or_default();
                    if fb.width() > 0 {
                        // Frame SPM is already authored around (0,0)..(tw,th) with negative outer border padding.
                        self.draw_spm(&spm, ui.save_thumb_frame_anim, -1, 0, true, tx, ty, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }
                let mx = (px + ui.save_msg_x as f32).max(tx + tw + 14.0);
                let line1 = if !meta.custom_comment.is_empty() {
                    meta.custom_comment.clone()
                } else {
                    meta.message_excerpt.chars().take(18).collect()
                };
                self.draw_text_styled(font, &format!("No.{}", slot + 1), mx, ty, time_px, 0.5, argb_to_rgba(ui.save_time_color, 1.0), msg_out_col, msg_out_lvl, 0, 1, 0);
                self.draw_text_styled(font, &line1, mx, ty + time_px + 8.0, msg_px, 0.5, argb_to_rgba(ui.save_comment_color, 1.0), msg_out_col, msg_out_lvl, 0, 1, 0);
                self.draw_text_styled(font, &meta.timestamp_str, mx, (ty + th - time_px).max(ty + time_px + msg_px + 16.0), time_px, 0.5, argb_to_rgba(ui.save_time_color, 1.0), msg_out_col, msg_out_lvl, 0, 0, 0);
                if vm.config_opt("adv_disp_2", 1) != 0 && vm.persistent.last_saved_slot == Some(slot) {
                    let nb = self.get_spm(&new_spm).map(|m| m.get_bounds(0, -1)).unwrap_or_default();
                    if nb.width() > 0 {
                        self.draw_spm(&new_spm, 0, -1, 0, true, tx + 10.0, ty + 24.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }
            } else {
                let mut drew_nd = false;
                if ui.save_no_data_anim >= 0 {
                    let nb = self.get_spm(&spm).map(|m| m.get_bounds(ui.save_no_data_anim, -1)).unwrap_or_default();
                    if nb.width() > 0 {
                        let sx = tw / nb.width() as f32;
                        let sy = th / nb.height().max(1) as f32;
                        self.draw_spm(&spm, ui.save_no_data_anim, -1, 0, true, tx - nb.left as f32 * sx, ty - nb.top as f32 * sy, sx, sy, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        drew_nd = true;
                    }
                }
                if !drew_nd {
                    self.batch.push_solid(tx, ty, tw, th, [0.12, 0.16, 0.24, 0.85]);
                    self.draw_text_styled(font, &format!("No.{}  NO DATA", slot + 1), tx + tw + 14.0, ty + th * 0.4, msg_px, 0.5, argb_to_rgba(ui.no_data_color, 1.0), msg_out_col, msg_out_lvl, 0, 1, 0);
                }
            }
        }
    }

    fn draw_native_message_window(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let ui = &vm.db.ui;
        let spm = ui.resolve_ui_spm(UiSpmKind::MessageWindow);
        let icon_spm = ui.resolve_ui_spm(UiSpmKind::MessageIcon);
        let pat = vm.message.window_pattern.clamp(0, 3) as usize;
        let win_alpha = (vm.persistent.config.window_alpha.clamp(0, 32) as f32) / 32.0;

        let mut eff_win_type = vm.message.window_type;
        // Config ADV "Simple Window on Event CG" (adv_chk_7)
        if eff_win_type == 0 && vm.config_opt("adv_chk_7", 0) != 0 && vm.stands.is_empty() {
            if let Some(pl) = vm.planes.get(&0) {
                if pl.visual_no >= 0 && vm.db.cg_mode_full.iter().any(|e| e.visual_nos.contains(&pl.visual_no)) {
                    eff_win_type = 1;
                }
            }
        }

        let (body_anim, frame_anim, wx, wy, tx_off, ty_off, max_w) = match eff_win_type {
            1 => (
                ui.simple_win_anim[pat][0],
                ui.simple_win_anim[pat][1],
                ui.msg_win_x as f32,
                ui.msg_win_y as f32,
                ui.msg_text_x as f32,
                ui.msg_text_y as f32,
                ui.msg_text_width.max(400) as f32,
            ),
            2 => (
                ui.novel_win_anim[pat][0],
                ui.novel_win_anim[pat][1],
                ui.novel_win_x as f32,
                ui.novel_win_y as f32,
                ui.novel_text_x as f32,
                ui.novel_text_y as f32,
                ui.novel_text_width.max(400) as f32,
            ),
            _ => (
                ui.normal_win_anim[pat][0],
                ui.normal_win_anim[pat][1],
                ui.msg_win_x as f32,
                ui.msg_win_y as f32,
                ui.msg_text_x as f32,
                ui.msg_text_y as f32,
                ui.msg_text_width.max(400) as f32,
            ),
        };

        // Config ADV "Sembunyikan wajah jika stand tampil" (adv_chk_8)
        let hide_face_with_stand = vm.config_opt("adv_chk_8", 0) != 0
            && vm.stands.values().any(|s| s.char_no == vm.message.char_no && !s.delete_on_fade_end);
        let has_face = vm.face_visible
            && !hide_face_with_stand
            && eff_win_type == 0
            && !vm.message.face_file.is_empty();

        let has_speaker = !vm.message.parsed.speaker.is_empty()
            && (eff_win_type == 0 || (eff_win_type == 1 && ui.show_name_in_simple));

        let draw_name = |this: &mut Self, font: &mut FontSystem| {
            if !has_speaker {
                return;
            }
            let (nb, nf) = if vm.message.window_type == 1 {
                (ui.name_win_simple_body, ui.name_win_simple_frame)
            } else {
                (ui.name_win_normal_body, ui.name_win_normal_frame)
            };
            let (nx, ny, ntx, nty, nalign) = if has_face {
                (
                    ui.name_win_x as f32,
                    ui.name_win_y as f32,
                    ui.name_text_x as f32,
                    ui.name_text_y as f32,
                    ui.name_align,
                )
            } else {
                (
                    ui.name_win_no_face_x as f32,
                    ui.name_win_no_face_y as f32,
                    ui.name_text_no_face_x as f32,
                    ui.name_text_no_face_y as f32,
                    ui.name_align_no_face,
                )
            };
            if nb >= 0 {
                this.draw_spm(&spm, nb, -1, 0, true, nx, ny, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0, 1.0, 1.0, win_alpha], [0.0; 4], None, false, false);
            }
            if nf >= 0 {
                this.draw_spm(&spm, nf, -1, 0, true, nx, ny, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0, 1.0, 1.0, 1.0], [0.0; 4], None, false, false);
            }
            let label = format!("{}{}{}", ui.name_prefix, vm.message.parsed.speaker, ui.name_suffix);
            let nspec = ui.name_font;
            let npx_h = nspec.height.max(16) as f32;
            let npx_w = if nspec.width > 0 { nspec.width as f32 } else { npx_h };
            let ncs = nspec.char_spacing as f32;
            let tw = font.measure_text_wh(&label, npx_w, npx_h, ncs);
            let draw_x = match nalign {
                1 => nx + ntx - tw * 0.5, // center
                2 => nx + ntx - tw,       // right
                _ => nx + ntx,            // left
            };
            let draw_y = ny + nty;
            let col = argb_to_rgba(vm.db.char_color_argb(vm.message.char_no, -1), 1.0);
            let outline = Some([
                nspec.outline_r as f32 / 255.0,
                nspec.outline_g as f32 / 255.0,
                nspec.outline_b as f32 / 255.0,
                0.94,
            ]);
            let n_out = if nspec.outline >= 0 {
                nspec.outline
            } else {
                vm.config_opt("msg_outline", ui.default_font_outline.clamp(0, 2))
            };
            let n_shd = if nspec.shadow >= 0 {
                nspec.shadow
            } else {
                vm.config_opt("msg_shadow", ui.default_font_shadow.clamp(0, 2))
            };
            let n_bold = if nspec.bold >= 0 {
                nspec.bold
            } else {
                vm.config_opt("msg_bold", ui.default_font_bold.clamp(0, 2))
            };
            let n_grad = if nspec.grad_type >= 0 {
                nspec.grad_type
            } else {
                vm.config_opt("msg_grad", ui.default_font_grad.clamp(0, 3))
            };
            this.draw_text_styled_wh(
                font, &label, draw_x, draw_y, npx_w, npx_h, ncs, col, outline, n_out, n_shd,
                n_bold, n_grad,
            );
        };

        // Name behind window if priority == 0
        if ui.name_win_priority == 0 {
            draw_name(self, font);
        }

        // Window body (user alpha) + frame (opaque)
        let mut drew_spm = false;
        if body_anim >= 0 {
            self.draw_spm(&spm, body_anim, -1, 0, true, wx, wy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0, 1.0, 1.0, win_alpha], [0.0; 4], None, false, false);
            drew_spm = true;
        }
        if frame_anim >= 0 {
            self.draw_spm(&spm, frame_anim, -1, 0, true, wx, wy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0, 1.0, 1.0, 1.0], [0.0; 4], None, false, false);
            drew_spm = true;
        }
        if !drew_spm {
            let sw = vm.db.screen_width as f32;
            let sh = vm.db.screen_height as f32;
            self.batch.push_solid(40.0, sh - 250.0, sw - 80.0, 220.0, [0.04, 0.06, 0.12, win_alpha * 0.88]);
        }

        // Face graphic + frame
        if has_face {
            if let Some((tex, tw, th)) = self.get_or_load_texture(&vm.message.face_file) {
                let fx = wx + ui.face_x as f32;
                let fy = wy + ui.face_y as f32;
                self.batch.push_rect(
                    tex,
                    BlendMode::Alpha,
                    fx,
                    fy,
                    tw as f32,
                    th as f32,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    [1.0; 4],
                    [0.0; 4],
                );
            }
            if ui.face_frame_anim >= 0 {
                self.draw_spm(
                    &spm,
                    ui.face_frame_anim,
                    -1,
                    0,
                    true,
                    wx + ui.face_x as f32,
                    wy + ui.face_y as f32,
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    [1.0; 4],
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
            }
        }

        // Name in front of window if priority != 0
        if ui.name_win_priority != 0 {
            draw_name(self, font);
        }

        // Message body text with Kinsoku, Ruby (@r), Color (@c), Size (@s), Bold (@b), Auto-indent, & Config MESSAGE styling.
        let base_spec = ui.get_message_font(3);
        let base_px_h = base_spec.height.max(12) as f32;
        let base_px_w = if base_spec.width > 0 { base_spec.width as f32 } else { base_px_h };
        let line_step = base_px_h + (base_spec.line_spacing as f32 * 0.65).clamp(4.0, 22.0);
        let rgb_r = (vm.config_opt("msg_rgb_26", 100) as f32 / 100.0).clamp(0.2, 1.0);
        let rgb_g = (vm.config_opt("msg_rgb_27", 100) as f32 / 100.0).clamp(0.2, 1.0);
        let rgb_b = (vm.config_opt("msg_rgb_28", 100) as f32 / 100.0).clamp(0.2, 1.0);
        let raw_base = argb_to_rgba(vm.db.char_color_argb(vm.message.char_no, -1), 1.0);
        let base_color = [raw_base[0] * rgb_r, raw_base[1] * rgb_g, raw_base[2] * rgb_b, raw_base[3]];
        let outline_level = if base_spec.outline >= 0 {
            base_spec.outline
        } else {
            vm.config_opt("msg_outline", ui.default_font_outline.clamp(0, 2))
        };
        let shadow_level = if base_spec.shadow >= 0 {
            base_spec.shadow
        } else {
            vm.config_opt("msg_shadow", ui.default_font_shadow.clamp(0, 2))
        };
        let base_bold = if base_spec.bold >= 0 {
            base_spec.bold
        } else {
            vm.config_opt("msg_bold", ui.default_font_bold.clamp(0, 2))
        };
        let grad_type = if base_spec.grad_type >= 0 {
            base_spec.grad_type
        } else {
            vm.config_opt("msg_grad", ui.default_font_grad.clamp(0, 3))
        };
        let outline_col = Some([
            base_spec.outline_r as f32 / 255.0,
            base_spec.outline_g as f32 / 255.0,
            base_spec.outline_b as f32 / 255.0,
            0.94,
        ]);

        let (start_x, start_y, eff_max_w) = if let Some((mx, my, mw)) = vm.message.custom_pos {
            (mx, my, mw)
        } else {
            (wx + tx_off, wy + ty_off, max_w)
        };
        let indent_x = if ui.auto_indent && vm.message.parsed.starts_with_quote {
            start_x + font.measure_char_wh('「', base_px_w, base_px_h)
        } else {
            start_x
        };
        let mut cur_x = start_x;
        let mut cur_y = start_y;
        let mut remaining = vm.message.revealed_chars.floor().max(0.0) as usize;
        let mut cur_bold = base_bold;
        let ruby_px_h = ui.ruby_font.height.clamp(10, 24) as f32;
        let ruby_px_w = if ui.ruby_font.width > 0 { ui.ruby_font.width.clamp(8, 24) as f32 } else { ruby_px_h };

        // Per-line message underline (`ui.msg_line_anim`):
        // Anchored to `start_x` (to the right of the face portrait) and drawn once beneath each
        // rendered text line BEFORE glyphs on that line, matching PC NeXAS across all builds.
        let show_underline = vm.persistent.config.show_msg_line && ui.msg_line_anim >= 0;
        let underline_bounds = if show_underline {
            self.get_spm(&spm)
                .map(|m| m.get_bounds(ui.msg_line_anim, -1))
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let underline_baked_pos = underline_bounds.top > 20;
        let mut last_underlined_y: Option<f32> = None;
        let ensure_line_underline = |this: &mut Self, line_y: f32, last_y: &mut Option<f32>| {
            if !show_underline {
                return;
            }
            if underline_baked_pos {
                if last_y.is_some() {
                    return;
                }
                *last_y = Some(line_y);
                this.draw_spm(
                    &spm,
                    ui.msg_line_anim,
                    -1,
                    0,
                    true,
                    wx,
                    wy,
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    [1.0, 1.0, 1.0, win_alpha.max(0.65)],
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
                return;
            }
            if last_y.is_some_and(|ly| (ly - line_y).abs() < 0.5) {
                return;
            }
            *last_y = Some(line_y);
            let ul_y = line_y + base_px_h + 2.0 - underline_bounds.top as f32;
            this.draw_spm(
                &spm,
                ui.msg_line_anim,
                -1,
                0,
                true,
                start_x,
                ul_y,
                1.0,
                1.0,
                0.0,
                0.0,
                0.0,
                [1.0, 1.0, 1.0, win_alpha.max(0.65)],
                [0.0; 4],
                None,
                false,
                false,
            );
        };

        for tok in &vm.message.parsed.tokens {
            if remaining == 0 && tok.kind != MsgTokenKind::Newline && tok.kind != MsgTokenKind::BoldToggle {
                break;
            }
            let spec = if tok.font_size_idx > 0 {
                ui.get_message_font(tok.font_size_idx)
            } else {
                base_spec
            };
            let px_h = spec.height.max(12) as f32;
            let px_w = if spec.width > 0 { spec.width as f32 } else { px_h };
            let cs = spec.char_spacing as f32;
            let tok_outline_col = Some([
                spec.outline_r as f32 / 255.0,
                spec.outline_g as f32 / 255.0,
                spec.outline_b as f32 / 255.0,
                0.94,
            ]);
            let col = if tok.color_index > 0 {
                argb_to_rgba(vm.db.char_color_argb(vm.message.char_no, tok.color_index), 1.0)
            } else {
                base_color
            };

            match tok.kind {
                MsgTokenKind::Newline => {
                    cur_x = indent_x;
                    cur_y += line_step;
                }
                MsgTokenKind::BoldToggle => {
                    cur_bold = if tok.pause_ms < 0 {
                        if cur_bold > 0 { 0 } else { 1 }
                    } else {
                        tok.pause_ms.clamp(0, 2)
                    };
                }
                MsgTokenKind::PauseMs
                | MsgTokenKind::WaitClick
                | MsgTokenKind::StandExpr
                | MsgTokenKind::Voice
                | MsgTokenKind::InstantOn
                | MsgTokenKind::PageBreak => {}
                MsgTokenKind::Ruby => {
                    let take_n = remaining.min(tok.text.chars().count());
                    let shown: String = tok.text.chars().take(take_n).collect();
                    let w = font.measure_text_wh(&shown, px_w, px_h, cs);
                    if cur_x > start_x && (cur_x - start_x) + w > eff_max_w {
                        cur_x = indent_x;
                        cur_y += line_step;
                    }
                    if take_n > 0 {
                        ensure_line_underline(self, cur_y, &mut last_underlined_y);
                    }
                    // Draw ruby centered above base text
                    if !tok.ruby.is_empty() && take_n > 0 {
                        let rw = font.measure_text_wh(&tok.ruby, ruby_px_w, ruby_px_h, 0.0);
                        let rx = cur_x + (w - rw) * 0.5;
                        let ry = cur_y - ruby_px_h - 2.0;
                        self.draw_text_styled_wh(font, &tok.ruby, rx, ry, ruby_px_w, ruby_px_h, 0.0, col, outline_col, outline_level.min(1), 0, cur_bold, grad_type);
                    }
                    cur_x = self.draw_text_styled_wh(font, &shown, cur_x, cur_y, px_w, px_h, cs, col, tok_outline_col, outline_level, shadow_level, cur_bold, grad_type);
                    remaining = remaining.saturating_sub(take_n);
                }
                MsgTokenKind::Text => {
                    let chars: Vec<char> = tok.text.chars().collect();
                    let mut idx = 0usize;
                    while idx < chars.len() && remaining > 0 {
                        let ch = chars[idx];
                        // Smart Latin/ASCII word wrapping: measure entire word so English/Indonesian words never break mid-word.
                        let is_word_char = ch.is_ascii_alphanumeric() || ch == '\'' || ch == '-';
                        if is_word_char && cur_x > start_x {
                            let mut w_end = idx;
                            let mut word_w = 0.0f32;
                            while w_end < chars.len()
                                && (chars[w_end].is_ascii_alphanumeric()
                                    || chars[w_end] == '\''
                                    || chars[w_end] == '-'
                                    || matches!(chars[w_end], '.' | ',' | '!' | '?' | ';' | ':'))
                            {
                                word_w += font.measure_char_wh(chars[w_end], px_w, px_h) + cs;
                                w_end += 1;
                            }
                            if word_w < eff_max_w * 0.85 && (cur_x - start_x) + word_w > eff_max_w {
                                cur_x = indent_x;
                                cur_y += line_step;
                            }
                        }
                        let adv = font.measure_char_wh(ch, px_w, px_h) + cs;
                        let prohibit = ui.kinsoku && is_kinsoku_head_prohibited(ch);
                        if !prohibit && !is_word_char && cur_x > start_x && (cur_x - start_x) + adv > eff_max_w {
                            cur_x = indent_x;
                            cur_y += line_step;
                            if ch == ' ' {
                                idx += 1;
                                remaining -= 1;
                                continue;
                            }
                        }
                        if cur_x == indent_x && ch == ' ' {
                            idx += 1;
                            remaining -= 1;
                            continue;
                        }
                        if !ch.is_whitespace() {
                            ensure_line_underline(self, cur_y, &mut last_underlined_y);
                        }
                        let mut buf = [0u8; 4];
                        let s = ch.encode_utf8(&mut buf);
                        cur_x = self.draw_text_styled_wh(font, s, cur_x, cur_y, px_w, px_h, 0.0, col, tok_outline_col, outline_level, shadow_level, cur_bold, grad_type) + cs;
                        idx += 1;
                        remaining -= 1;
                    }
                }
            }
        }

        // WaitIcon (animated when fully revealed OR paused on @k/@p mid-line wait.)
        if vm.persistent.config.show_wait_icon
            && vm.message.waiting_click
            && (vm.message.mid_wait_click
                || vm.message.revealed_chars + 0.5 >= vm.message.parsed.total_chars as f32)
        {
            let anim = if vm.message.mid_wait_click
                && vm.message.mid_wait_is_page
                && ui.wait_icon_enter_anim >= 0
            {
                ui.wait_icon_enter_anim
            } else if vm.message.is_already_read && ui.wait_icon_read_anim >= 0 {
                ui.wait_icon_read_anim
            } else {
                ui.wait_icon_normal_anim
            };
            if anim >= 0 {
                self.draw_spm(
                    &icon_spm,
                    anim,
                    -1,
                    vm.message.wait_icon_timer_ms as i64,
                    true,
                    wx + ui.wait_icon_x as f32,
                    wy + ui.wait_icon_y as f32,
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    [1.0; 4],
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
            }
        }

        // Already-read mark
        if vm.persistent.config.show_already_icon
            && vm.message.is_already_read
            && ui.already_mark_anim >= 0
        {
            self.draw_spm(
                &icon_spm,
                ui.already_mark_anim,
                -1,
                vm.clock_ms as i64,
                true,
                wx + ui.already_mark_x as f32,
                wy + ui.already_mark_y as f32,
                1.0,
                1.0,
                0.0,
                0.0,
                0.0,
                [1.0; 4],
                [0.0; 4],
                None,
                false,
                false,
            );
        }
    }

    /// Compute exact native SelectMenu choice button rects using `SelectMenu.spm` native height,
    /// `system.dat` `select_min_width` / `select_step_y`, and exact measured `ui.choice_font` widths
    /// (`Config/selectmenu.h`: automatically widens all buttons when any choice text exceeds `select_min_width`).
    pub fn compute_native_choice_rects(&mut self, vm: &NexasVm, font: &mut FontSystem) -> Vec<(f32, f32, f32, f32)> {
        let count = vm.choices.len();
        if count == 0 {
            return Vec::new();
        }
        let ui = &vm.db.ui;
        let spm = ui.resolve_ui_spm(UiSpmKind::SelectMenu);
        let sw = vm.db.screen_width as f32;
        let sh = vm.db.screen_height as f32;
        let cspec = ui.choice_font;
        let px_h = cspec.height.max(18) as f32;
        let px_w = if cspec.width > 0 { cspec.width as f32 } else { px_h };
        let cs = cspec.char_spacing as f32;

        let (lw, rw, native_h) = if ui.select_left_anim >= 0 && ui.select_center_anim >= 0 && ui.select_right_anim >= 0 {
            let lb = self.get_spm(&spm).map(|m| m.get_bounds(ui.select_left_anim, -1)).unwrap_or_default();
            let cb = self.get_spm(&spm).map(|m| m.get_bounds(ui.select_center_anim, -1)).unwrap_or_default();
            let rb = self.get_spm(&spm).map(|m| m.get_bounds(ui.select_right_anim, -1)).unwrap_or_default();
            (
                lb.width().max(12) as f32,
                rb.width().max(12) as f32,
                cb.height().max(36) as f32,
            )
        } else {
            (24.0, 24.0, (px_h + 14.0).clamp(48.0, 76.0))
        };

        let mut max_tw = 0.0f32;
        for ch in &vm.choices {
            let tw = font.measure_text_wh(&ch.text, px_w, px_h, cs);
            if tw > max_tw {
                max_tw = tw;
            }
        }
        let pad_x = (lw + rw + 80.0).max(96.0);
        let btn_w = (ui.select_min_width.max(300) as f32)
            .max(max_tw + pad_x)
            .min(sw * 0.92);
        let btn_h = native_h;
        let step_y = (ui.select_step_y.max(48) as f32).max(btn_h + 10.0);
        let total_h = (count as f32 - 1.0) * step_y + btn_h;
        let avail_h = if vm.message.window_open && ui.msg_win_y > 240 {
            ui.msg_win_y as f32
        } else {
            sh
        };
        let start_y = ((avail_h - total_h) * 0.5).max(40.0);
        let x = (sw - btn_w) * 0.5;
        (0..count)
            .map(|i| (x, start_y + i as f32 * step_y, btn_w, btn_h))
            .collect()
    }

    fn draw_native_choices(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let ui = &vm.db.ui;
        let spm = ui.resolve_ui_spm(UiSpmKind::SelectMenu);
        let rects = if vm.last_choice_rects.len() == vm.choices.len() {
            vm.last_choice_rects.clone()
        } else {
            self.compute_native_choice_rects(vm, font)
        };
        let cspec = ui.choice_font;
        let px_h = cspec.height.max(18) as f32;
        let px_w = if cspec.width > 0 { cspec.width as f32 } else { px_h };
        let cs = cspec.char_spacing as f32;
        let c_out = if cspec.outline >= 0 {
            cspec.outline
        } else {
            vm.config_opt("msg_outline", ui.default_font_outline.clamp(0, 2))
        };
        let c_shd = if cspec.shadow >= 0 {
            cspec.shadow
        } else {
            vm.config_opt("msg_shadow", ui.default_font_shadow.clamp(0, 2))
        };
        let c_bold = if cspec.bold >= 0 {
            cspec.bold
        } else {
            vm.config_opt("msg_bold", ui.default_font_bold.clamp(0, 2))
        };
        let c_grad = if cspec.grad_type >= 0 {
            cspec.grad_type
        } else {
            vm.config_opt("msg_grad", ui.default_font_grad.clamp(0, 3))
        };
        let out_col = Some([
            cspec.outline_r as f32 / 255.0,
            cspec.outline_g as f32 / 255.0,
            cspec.outline_b as f32 / 255.0,
            0.94,
        ]);

        for (i, ((x, y, w, h), ch)) in rects.into_iter().zip(vm.choices.iter()).enumerate() {
            let hovered = vm.hovered_choice == i as i32;
            let (la, ca, ra) = if hovered {
                (ui.select_sel_left_anim, ui.select_sel_center_anim, ui.select_sel_right_anim)
            } else {
                (ui.select_left_anim, ui.select_center_anim, ui.select_right_anim)
            };

            let mut drew_3part = false;
            if la >= 0 && ca >= 0 && ra >= 0 {
                if let Some(model) = self.get_spm(&spm) {
                    let lb = model.get_bounds(la, -1);
                    let cb = model.get_bounds(ca, -1);
                    let rb = model.get_bounds(ra, -1);
                    let lw = lb.width().max(1) as f32;
                    let rw = rb.width().max(1) as f32;
                    let cw = cb.width().max(1) as f32;
                    let mid_w = (w - lw - rw).max(16.0);
                    let sy = if cb.height() > 0 { h / cb.height() as f32 } else { 1.0 };
                    // Detect when normal & selected anims share identical art (e.g. Seifuku AdvSelectBase.png):
                    // Apply hover tint contrast when normal and selected animations share one sprite.
                    let same_art = {
                        let p0 = model.resolve_patterns_at_time(ui.select_center_anim, -1, 0, true);
                        let p1 = model.resolve_patterns_at_time(ui.select_sel_center_anim, -1, 0, true);
                        match (p0.first().and_then(|p| p.layers.first()), p1.first().and_then(|p| p.layers.first())) {
                            (Some(a), Some(b)) => a.img_idx == b.img_idx && a.src_left == b.src_left && a.src_top == b.src_top,
                            _ => false,
                        }
                    };
                    let bar_tint = if same_art {
                        if hovered { [1.08, 1.04, 1.06, 1.0] } else { [0.92, 0.92, 0.95, 1.0] }
                    } else {
                        [1.0; 4]
                    };
                    // Helper to draw a 3-part slice with 1-texel inner UV inset on stretched horizontal edges
                    // so bilinear filtering NEVER samples transparent atlas padding (eliminates cap seams.).
                    let draw_slice = |this: &mut Self, anim: i32, dx: f32, dy: f32, sx: f32, sy_s: f32, inset_x: bool| {
                        let pats = model.resolve_patterns_at_time(anim, -1, 0, true);
                        for pat in pats {
                            for ly in &pat.layers {
                                if ly.img_idx < 0 || (ly.img_idx as usize) >= model.images.len() {
                                    continue;
                                }
                                let img_name = &model.images[ly.img_idx as usize];
                                let Some((tex, tw, th)) = this.get_or_load_texture(img_name) else {
                                    continue;
                                };
                                if tw == 0 || th == 0 { continue; }
                                let twf = tw as f32;
                                let thf = th as f32;
                                let pad = if inset_x && (ly.src_right - ly.src_left) > 4 { 1.5 } else { 0.0 };
                                let u0 = (ly.src_left as f32 + pad) / twf;
                                let u1 = (ly.src_right as f32 - pad) / twf;
                                let v0 = ly.src_top as f32 / thf;
                                let v1 = ly.src_bottom as f32 / thf;
                                let qx = dx + ly.dst_left as f32 * sx;
                                let qy = dy + ly.dst_top as f32 * sy_s;
                                let qw = (ly.dst_right - ly.dst_left) as f32 * sx;
                                let qh = (ly.dst_bottom - ly.dst_top) as f32 * sy_s;
                                this.batch.push_rect(tex, BlendMode::Alpha, qx, qy, qw, qh, u0, v0, u1, v1, bar_tint, [0.0; 4]);
                            }
                        }
                    };
                    let mid_sx = (mid_w + 2.0) / cw;
                    draw_slice(self, la, x - lb.left as f32, y - lb.top as f32 * sy, 1.0, sy, false);
                    draw_slice(self, ca, x + lw - 1.0 - cb.left as f32 * mid_sx, y - cb.top as f32 * sy, mid_sx, sy, true);
                    draw_slice(self, ra, x + lw + mid_w - rb.left as f32, y - rb.top as f32 * sy, 1.0, sy, false);
                    drew_3part = true;
                }
            }
            if !drew_3part {
                let bg = if hovered {
                    [0.24, 0.40, 0.68, 0.94]
                } else {
                    [0.08, 0.11, 0.19, 0.88]
                };
                self.batch.push_solid(x, y, w, h, bg);
            }

            // If an exceptionally long choice still exceeds max screen width, shrink cleanly to fit.
            let inner_max_w = (w - 48.0).max(120.0);
            let raw_tw = font.measure_text_wh(&ch.text, px_w, px_h, cs);
            let fit_scale = if raw_tw > inner_max_w {
                (inner_max_w / raw_tw).clamp(0.55, 1.0)
            } else {
                1.0
            };
            let draw_w = px_w * fit_scale;
            let draw_h = px_h * fit_scale;
            let tw = font.measure_text_wh(&ch.text, draw_w, draw_h, cs);
            let tx = x + (w - tw) * 0.5;
            let ty = y + (h - draw_h) * 0.5;
            let tcol = if ch.disabled {
                [0.55, 0.55, 0.55, 0.8]
            } else {
                argb_to_rgba(ui.select_unseen_color, 1.0)
            };
            self.draw_text_styled_wh(
                font, &ch.text, tx, ty, draw_w, draw_h, cs, tcol, out_col, c_out, c_shd, c_bold,
                c_grad,
            );
        }
    }

    /// 4-way radial hold-drag gesture HUD centered around the touch origin.
    /// Uses each game's `Command.spm` (or `Interface.spm[command_anim_base]`) tiles and icons.
    fn draw_touch_hold_hud(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let hud = &vm.touch_hold_hud;
        if !hud.active || vm.persistent.config.cursor_mode {
            return;
        }
        let ui = &vm.db.ui;
        let sh = vm.db.screen_height as f32;
        let sc = (sh / 1080.0).clamp(0.62, 1.25);
        let ox = hud.origin_x;
        let oy = hud.origin_y;
        let cmd_spm = ui.resolve_ui_spm(UiSpmKind::Command);
        let cmd_base = ui.command_anim_base;
        let has_cmd_spm = self.get_spm(&cmd_spm).is_some();

        // Per-VN native center hub derived from Command.spm tile (clean translucent white center dot, no garish yellow box.)
        let frame_c = argb_to_rgba(ui.info_msg_frame_color, 0.84);
        let ring_r = 22.0 * sc;
        let dot_r = 8.0 * sc;
        if has_cmd_spm {
            let bg_b = self.get_spm(&cmd_spm).map(|m| m.get_bounds(cmd_base, -1)).unwrap_or_default();
            if bg_b.width() > 0 && bg_b.height() > 0 {
                let csc = ((ring_r * 2.4) / bg_b.width().max(bg_b.height()) as f32).clamp(0.3, 1.0);
                let cx = ox - (bg_b.left as f32 + bg_b.width() as f32 * 0.5) * csc;
                let cy = oy - (bg_b.top as f32 + bg_b.height() as f32 * 0.5) * csc;
                self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, cx, cy, csc, csc, 0.0, 0.0, 0.0, [1.0, 1.0, 1.0, 0.88], [0.0; 4], None, false, false);
            } else {
                self.batch.push_solid(ox - ring_r, oy - ring_r, ring_r * 2.0, ring_r * 2.0, frame_c);
            }
        } else {
            self.batch.push_solid(ox - ring_r, oy - ring_r, ring_r * 2.0, ring_r * 2.0, frame_c);
        }
        self.batch.push_solid(ox - dot_r, oy - dot_r, dot_r * 2.0, dot_r * 2.0, [1.0, 1.0, 1.0, 0.90]);

        // 4 directions: 0=Up, 1=Down, 2=Left, 3=Right (exact match to Config -> TOUCH PANEL.)
        let tile_dist = 138.0 * sc;
        let dot_dist = 62.0 * sc;
        let tile_sz = 96.0 * sc;
        let dirs: [(usize, f32, f32, &str, &str); 4] = [
            (0, 0.0, -1.0, "▲", "UP"),
            (1, 0.0, 1.0, "▼", "DOWN"),
            (2, -1.0, 0.0, "◀", "LEFT"),
            (3, 1.0, 0.0, "▶", "RIGHT"),
        ];

        for &(dir, dx, dy, arrow, fallback_lbl) in &dirs {
            let sel = hud.selected_dir == Some(dir);
            let apx = if sel { 22.0 * sc } else { 18.0 * sc };
            let aw = font.measure_text(arrow, apx, 0.0);
            self.draw_text_styled(
                font,
                arrow,
                ox + dx * (dot_dist * 0.72) - aw * 0.5,
                oy + dy * (dot_dist * 0.72) - apx * 0.5,
                apx,
                0.0,
                if sel { [1.0, 1.0, 1.0, 1.0] } else { [0.92, 0.92, 0.96, 0.85] },
                Some([0.0, 0.0, 0.0, 0.85]),
                1,
                0,
                1,
                0,
            );

            // Command icon tile rendered with each VN's native Command.spm / Interface.spm artwork.
            let tx = ox + dx * tile_dist;
            let ty = oy + dy * tile_dist;
            let scale_tile = if sel { 1.18 } else { 1.0 };
            let half = tile_sz * 0.5 * scale_tile;
            let cmd_anim = vm.effective_touch_cmd(dir);
            let mut drew_native = false;
            if has_cmd_spm && cmd_anim > 0 {
                let bg_b = self.get_spm(&cmd_spm).map(|m| m.get_bounds(cmd_base, -1)).unwrap_or_default();
                let icon_a = cmd_base + cmd_anim;
                let ic_b = self.get_spm(&cmd_spm).map(|m| m.get_bounds(icon_a, -1)).unwrap_or_default();
                let ref_b = if bg_b.width() > 0 && bg_b.height() > 0 { bg_b } else { ic_b };
                if ref_b.width() > 0 && ref_b.height() > 0 {
                    let isc = ((half * 2.0) / ref_b.width().max(ref_b.height()) as f32).clamp(0.4, 2.2);
                    let cx = tx - (ref_b.left as f32 + ref_b.width() as f32 * 0.5) * isc;
                    let cy = ty - (ref_b.top as f32 + ref_b.height() as f32 * 0.5) * isc;
                    let tint = if sel { [1.22, 1.22, 1.22, 1.0] } else { [0.95, 0.95, 0.95, 0.92] };
                    if bg_b.width() > 0 {
                        self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, cx, cy, isc, isc, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                    }
                    if ic_b.width() > 0 {
                        self.draw_spm(&cmd_spm, icon_a, -1, 0, true, cx, cy, isc, isc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                    drew_native = true;
                }
            }
            if !drew_native {
                let bg = if sel { [0.22, 0.26, 0.36, 0.96] } else { [0.08, 0.10, 0.16, 0.88] };
                self.batch.push_solid(tx - half, ty - half, half * 2.0, half * 2.0, bg);
                let lpx = 20.0 * sc;
                let lw = font.measure_text(fallback_lbl, lpx, 0.5);
                self.draw_text_styled(font, fallback_lbl, tx - lw * 0.5, ty - lpx * 0.5, lpx, 0.5, [1.0; 4], Some([0.0, 0.0, 0.0, 0.8]), 1, 0, 1, 0);
            }
        }

        // Subtle live drag thumb indicator clamped cleanly inside the center arrow zone
        let mut ddx = hud.cur_x - ox;
        let mut ddy = hud.cur_y - oy;
        let dlen = (ddx * ddx + ddy * ddy).sqrt();
        let max_r = dot_dist * 0.88;
        if dlen > max_r && dlen > 0.001 {
            ddx *= max_r / dlen;
            ddy *= max_r / dlen;
        }
        if dlen > 8.0 * sc {
            let kr = 8.0 * sc;
            self.batch.push_solid(ox + ddx - kr - 2.0, oy + ddy - kr - 2.0, (kr + 2.0) * 2.0, (kr + 2.0) * 2.0, [0.0, 0.0, 0.0, 0.65]);
            self.batch.push_solid(ox + ddx - kr, oy + ddy - kr, kr * 2.0, kr * 2.0, [1.0, 1.0, 1.0, 0.96]);
        }
    }

    fn draw_native_control_bar(&mut self, vm: &NexasVm) {
        let ui = &vm.db.ui;
        let spm = ui.resolve_ui_spm(UiSpmKind::ControlBar);
        let (bar_x, bar_y, btns) = vm.control_bar_rects(self);
        if ui.control_bar_anim >= 0 {
            self.draw_spm(
                &spm,
                ui.control_bar_anim,
                -1,
                0,
                true,
                bar_x,
                bar_y,
                1.0,
                1.0,
                0.0,
                0.0,
                0.0,
                [1.0; 4],
                [0.0; 4],
                None,
                false,
                false,
            );
        }
        for &(idx, rx, ry, rw, rh, anim_normal, anim_off, _) in &btns {
            let hov = vm.mouse_x >= rx
                && vm.mouse_x <= rx + rw
                && vm.mouse_y >= ry
                && vm.mouse_y <= ry + rh;
            let b_def = ui.control_bar_buttons.get(idx);
            let cursor_a = b_def.map(|b| b.anim_cursor).unwrap_or(-1);
            let base_anim = if idx == 0 && !vm.persistent.config.control_bar_locked && anim_off >= 0 {
                anim_off
            } else {
                anim_normal
            };
            let (anim, tint) = if hov && cursor_a >= 0 {
                (cursor_a, [1.0; 4])
            } else if hov {
                (base_anim, [1.22, 1.22, 1.22, 1.0])
            } else {
                (base_anim, [1.0; 4])
            };
            if anim >= 0 {
                let bb = self.get_spm(&spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                self.draw_spm(
                    &spm,
                    anim,
                    -1,
                    0,
                    true,
                    rx - bb.left as f32,
                    ry - bb.top as f32,
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    tint,
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
            }
        }
    }

    fn draw_bottom_system_bar(&mut self, vm: &NexasVm, active_idx: Option<usize>) {
        let ui = &vm.db.ui;
        let sb_spm = ui.resolve_ui_spm(UiSpmKind::SystemBar);
        let (bar_x, bar_y, btns) = vm.system_bar_rects(self);
        if btns.is_empty() {
            return;
        }
        if ui.system_bar_anim >= 0 {
            let bg_b = self
                .get_spm(&sb_spm)
                .map(|m| m.get_bounds(ui.system_bar_anim, -1))
                .unwrap_or_default();
            if bg_b.width() > 0 {
                let max_r = btns
                    .iter()
                    .map(|&(_, rx, _, rw, _, _, _)| rx + rw)
                    .fold(bar_x + bg_b.width() as f32, f32::max);
                let sx = ((max_r - bar_x + 16.0) / bg_b.width() as f32).max(1.0);
                self.draw_spm(
                    &sb_spm,
                    ui.system_bar_anim,
                    -1,
                    0,
                    true,
                    bar_x - bg_b.left as f32,
                    bar_y - bg_b.top as f32,
                    sx,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    [1.0; 4],
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
            }
        }
        for &(idx, rx, ry, rw, rh, anim_normal, _) in &btns {
            let is_active = active_idx == Some(idx);
            let hov = !is_active
                && vm.mouse_x >= rx
                && vm.mouse_x <= rx + rw
                && vm.mouse_y >= ry
                && vm.mouse_y <= ry + rh;
            let b_def = ui.system_bar_buttons.get(idx);
            let anim_off = b_def.map(|b| b.anim_off).unwrap_or(-1);
            let anim_cursor = b_def.map(|b| b.anim_cursor).unwrap_or(-1);
            let (anim, tint) = if is_active {
                if anim_off >= 0 {
                    (anim_off, [1.0; 4])
                } else {
                    (anim_normal, [0.55, 0.55, 0.55, 1.0])
                }
            } else if hov && anim_cursor >= 0 {
                (anim_cursor, [1.0; 4])
            } else if hov {
                (anim_normal, [1.24, 1.24, 1.24, 1.0])
            } else {
                (anim_normal, [1.0; 4])
            };
            if anim >= 0 {
                let b = self.get_spm(&sb_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                self.draw_spm(
                    &sb_spm,
                    anim,
                    -1,
                    0,
                    true,
                    rx - b.left as f32,
                    ry - b.top as f32,
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    tint,
                    [0.0; 4],
                    None,
                    false,
                    false,
                );
            }
        }
    }

    fn draw_adv_sample_preview(&mut self, vm: &NexasVm, font: &mut FontSystem, panel_y: f32) {
        let ui = &vm.db.ui;
        let sample = &ui.adv_sample;
        if sample.width <= 0 || sample.height <= 0 {
            return;
        }
        let sw = vm.db.screen_width.max(1) as f32;
        let sh = vm.db.screen_height.max(1) as f32;
        let sx = sample.x as f32;
        let sy = sample.y as f32 + panel_y;
        let bw = sample.width as f32;
        let bh = sample.height as f32;
        let clip = [sx, sy, sx + bw, sy + bh];
        let scale_x = bw / sw;
        let scale_y = bh / sh;

        // 1. Sample Background Visual CG
        if let Some(vis) = vm.db.visuals.get(sample.bg_visual_no as usize) {
            if let Some((tex, tw, th)) = self.get_or_load_texture(&vis.base_file) {
                self.batch.push_rect(
                    tex,
                    BlendMode::Alpha,
                    sx,
                    sy,
                    bw,
                    bh,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    [1.0; 4],
                    [0.0; 4],
                );
                if !vis.parts_file.is_empty() && tw > 0 && th > 0 {
                    if let Some((ptex, ptw, pth)) = self.get_or_load_texture(&vis.parts_file) {
                        let px_sc = bw / tw as f32;
                        let py_sc = bh / th as f32;
                        self.batch.push_rect(
                            ptex,
                            BlendMode::Alpha,
                            sx + vis.parts_x as f32 * px_sc,
                            sy + vis.parts_y as f32 * py_sc,
                            ptw as f32 * px_sc,
                            pth as f32 * py_sc,
                            0.0,
                            0.0,
                            1.0,
                            1.0,
                            [1.0; 4],
                            [0.0; 4],
                        );
                    }
                }
            }
        } else {
            self.batch.push_solid(sx, sy, bw, bh, [0.16, 0.22, 0.30, 1.0]);
        }

        // 2. Sample Character Stand(s) clipped cleanly to the sample viewport
        for &(stand_no, pos_slot) in &sample.stands {
            if let Some(st) = vm.db.stands.get(stand_no as usize) {
                let sp = vm.db.get_stand_pos(pos_slot);
                let draw_x = sx + sp.x as f32 * scale_x;
                let draw_y = sy + (sp.y + vm.db.stand_add_y) as f32 * scale_y;
                self.draw_spm_clipped(
                    &st.spm_file,
                    st.anim_no,
                    st.pat_no,
                    vm.clock_ms as i64,
                    true,
                    draw_x,
                    draw_y,
                    scale_x,
                    scale_y,
                    [1.0; 4],
                    clip,
                );
            }
        }

        // 3. Scaled MessageWindow + NameWindow + Face Portrait + SaveBar + ControlBar (1:1 Windows Config ADV.)
        let win_alpha = (vm.persistent.config.window_alpha.clamp(0, 32) as f32) / 32.0;
        let msg_spm = ui.resolve_ui_spm(UiSpmKind::MessageWindow);
        let wx = sx + ui.msg_win_x as f32 * scale_x;
        let wy = sy + ui.msg_win_y as f32 * scale_y;
        let body_a = ui.normal_win_anim[0][0];
        let frame_a = ui.normal_win_anim[0][1];
        if body_a >= 0 {
            self.draw_spm_clipped(
                &msg_spm,
                body_a,
                -1,
                0,
                true,
                wx,
                wy,
                scale_x,
                scale_y,
                [1.0, 1.0, 1.0, win_alpha],
                clip,
            );
        }
        if frame_a >= 0 {
            self.draw_spm_clipped(
                &msg_spm,
                frame_a,
                -1,
                0,
                true,
                wx,
                wy,
                scale_x,
                scale_y,
                [1.0; 4],
                clip,
            );
        }
        if vm.persistent.config.show_msg_line && ui.msg_line_anim >= 0 {
            self.draw_spm_clipped(
                &msg_spm,
                ui.msg_line_anim,
                -1,
                0,
                true,
                wx,
                wy,
                scale_x,
                scale_y,
                [1.0, 1.0, 1.0, win_alpha.max(0.5)],
                clip,
            );
        }
        // Scaled NameWindow frame/body behind sample speaker name
        let show_face = vm.config_opt("adv_chk_8", 0) == 0 && ui.default_face_show_mode != 0;
        let mut drew_sample_face = false;
        if show_face {
            if let Some(&(sno, _)) = sample.stands.first() {
                if let Some(st) = vm.db.stands.get(sno as usize) {
                    if !st.face_file.is_empty() {
                        let cand = format!("{}{}", ui.face_prefix, st.face_file);
                        let ftex = self
                            .get_or_load_texture(&cand)
                            .or_else(|| self.get_or_load_texture(&st.face_file));
                        if let Some((tex, fw, fh)) = ftex {
                            let dw = fw as f32 * scale_x;
                            let dh = fh as f32 * scale_y;
                            let fx = sx + ui.face_x as f32 * scale_x;
                            let fy = sy + (sh - fh as f32 + ui.face_y as f32).clamp(0.0, sh - fh as f32) * scale_y;
                            let x0 = fx.max(clip[0]);
                            let y0 = fy.max(clip[1]);
                            let x1 = (fx + dw).min(clip[2]);
                            let y1 = (fy + dh).min(clip[3]);
                            if x1 > x0 && y1 > y0 && dw > 0.0 && dh > 0.0 {
                                let u0 = (x0 - fx) / dw;
                                let v0 = (y0 - fy) / dh;
                                let u1 = (x1 - fx) / dw;
                                let v1 = (y1 - fy) / dh;
                                self.batch.push_rect(tex, BlendMode::Alpha, x0, y0, x1 - x0, y1 - y0, u0, v0, u1, v1, [1.0; 4], [0.0; 4]);
                                drew_sample_face = true;
                            }
                        }
                    }
                }
            }
        }
        if !sample.speaker.is_empty() {
            let (nx, ny) = if drew_sample_face {
                (sx + ui.name_win_x as f32 * scale_x, sy + ui.name_win_y as f32 * scale_y)
            } else {
                (sx + ui.name_win_no_face_x as f32 * scale_x, sy + ui.name_win_no_face_y as f32 * scale_y)
            };
            if ui.name_win_normal_body >= 0 {
                self.draw_spm_clipped(&msg_spm, ui.name_win_normal_body, -1, 0, true, nx, ny, scale_x, scale_y, [1.0, 1.0, 1.0, win_alpha], clip);
            }
            if ui.name_win_normal_frame >= 0 {
                self.draw_spm_clipped(&msg_spm, ui.name_win_normal_frame, -1, 0, true, nx, ny, scale_x, scale_y, [1.0; 4], clip);
            }
        }
        // Scaled right-edge SaveBar preview (background + ALL numbered 1..12 buttons.) when adv_disp_0 is ON
        if vm.config_opt("adv_disp_0", 1) != 0 && !ui.save_bar_buttons.is_empty() {
            let sb_spm = ui.resolve_ui_spm(UiSpmKind::Save);
            let bg_b = self.get_spm(&sb_spm).map(|m| m.get_bounds(0, -1)).unwrap_or_default();
            let bar_w = if bg_b.width() > 0 { bg_b.width() as f32 } else { ui.bar_width.max(30) as f32 };
            let bar_h = if bg_b.height() > 0 { bg_b.height() as f32 } else { sh * 0.84 };
            let bar_x_v = sw - bar_w;
            let bar_y_v = ((sh - bar_h) * 0.5).max(0.0);
            self.draw_spm_clipped(
                &sb_spm,
                0,
                -1,
                0,
                true,
                sx + bar_x_v * scale_x,
                sy + bar_y_v * scale_y,
                scale_x,
                scale_y,
                [1.0; 4],
                clip,
            );
            for (bi, b) in ui.save_bar_buttons.iter().enumerate() {
                if b.anim_normal < 0 {
                    continue;
                }
                let bx = bar_x_v + b.x as f32;
                let by = bar_y_v + b.y as f32;
                self.draw_spm_clipped(
                    &sb_spm,
                    b.anim_normal,
                    -1,
                    0,
                    true,
                    sx + bx * scale_x,
                    sy + by * scale_y,
                    scale_x,
                    scale_y,
                    [1.0; 4],
                    clip,
                );
                // Slot buttons (indices 1..=12) also show their native 1..12 digits inside SaveBar.
                if (1..=12).contains(&bi) && ui.save_num_normal_anims[0] >= 0 {
                    let bb = self.get_spm(&sb_spm).map(|m| m.get_bounds(b.anim_normal, -1)).unwrap_or_default();
                    let cx_v = bx + (bb.left + bb.right) as f32 * 0.5;
                    let cy_v = by + (bb.top + bb.bottom) as f32 * 0.5;
                    if bi < 10 {
                        let a = ui.save_num_normal_anims[bi];
                        if a >= 0 {
                            self.draw_spm_clipped(&sb_spm, a, -1, 0, true, sx + cx_v * scale_x, sy + cy_v * scale_y, scale_x, scale_y, [1.0; 4], clip);
                        }
                    } else {
                        let a10 = ui.save_num_normal_anims[bi / 10];
                        let a1 = ui.save_num_normal_anims[bi % 10];
                        let dx_dig = if sw >= 1600.0 { 6.0 } else { 4.5 };
                        if a10 >= 0 {
                            self.draw_spm_clipped(&sb_spm, a10, -1, 0, true, sx + (cx_v - dx_dig) * scale_x, sy + cy_v * scale_y, scale_x, scale_y, [1.0; 4], clip);
                        }
                        if a1 >= 0 {
                            self.draw_spm_clipped(&sb_spm, a1, -1, 0, true, sx + (cx_v + dx_dig) * scale_x, sy + cy_v * scale_y, scale_x, scale_y, [1.0; 4], clip);
                        }
                    }
                }
            }
        }
        // Scaled bottom SpeedControlBar / AutoModeBar preview inside Display Sample when adv_disp_1 is ON
        // (1:1 match to Windows Config ADV across Ai Kiss, Aonatsu, Seifuku, Seifuku 2.5, and Nekura.)
        if vm.config_opt("adv_disp_1", 1) != 0 && ui.auto_mode_bar_anim >= 0 {
            let ab_spm = ui.resolve_ui_spm(UiSpmKind::AutoModeBar);
            let ab = self
                .get_spm(&ab_spm)
                .map(|m| m.get_bounds(ui.auto_mode_bar_anim, -1))
                .unwrap_or_default();
            if ab.width() > 0 && ab.height() > 0 {
                let ax_v = if ui.auto_mode_bar_x > 0 {
                    ui.auto_mode_bar_x as f32
                } else {
                    (sw - ab.width() as f32) * 0.5
                } - ab.left as f32;
                let ay_v = (sh - ab.height() as f32) - ab.top as f32;
                self.draw_spm_clipped(
                    &ab_spm,
                    ui.auto_mode_bar_anim,
                    -1,
                    0,
                    true,
                    sx + ax_v * scale_x,
                    sy + ay_v * scale_y,
                    scale_x,
                    scale_y,
                    [1.0; 4],
                    clip,
                );
            }
        }
        // Live preview of WaitIcon & AlreadyMark toggles inside ADV Display Sample.
        let icon_spm = ui.resolve_ui_spm(UiSpmKind::MessageIcon);
        if vm.persistent.config.show_wait_icon && ui.wait_icon_normal_anim >= 0 {
            self.draw_spm_clipped(
                &icon_spm,
                ui.wait_icon_normal_anim,
                -1,
                vm.clock_ms as i64,
                true,
                wx + ui.wait_icon_x as f32 * scale_x,
                wy + ui.wait_icon_y as f32 * scale_y,
                scale_x,
                scale_y,
                [1.0; 4],
                clip,
            );
        }
        if vm.persistent.config.show_already_icon && ui.already_mark_anim >= 0 {
            self.draw_spm_clipped(
                &icon_spm,
                ui.already_mark_anim,
                -1,
                vm.clock_ms as i64,
                true,
                wx + ui.already_mark_x as f32 * scale_x,
                wy + ui.already_mark_y as f32 * scale_y,
                scale_x,
                scale_y,
                [1.0; 4],
                clip,
            );
        }

        // 4. Scaled Sample Speaker & Message Text (bold 8-directional outline matching Windows NeXAS.)
        let spk_px = (ui.name_font.height.max(22) as f32 * scale_y).clamp(12.0, 26.0);
        let msg_px = (ui.get_message_font(3).height.max(22) as f32 * scale_y).clamp(12.0, 24.0);
        let mut spk_col = argb_to_rgba(vm.db.char_color_argb(0, -1), 1.0);
        if spk_col[0] + spk_col[1] + spk_col[2] < 0.2 {
            spk_col = [1.0, 1.0, 1.0, 1.0];
        }
        let outline = Some([
            ui.name_font.outline_r as f32 / 255.0,
            ui.name_font.outline_g as f32 / 255.0,
            ui.name_font.outline_b as f32 / 255.0,
            0.96,
        ]);
        if !sample.speaker.is_empty() {
            let (base_nx, base_ny) = if drew_sample_face {
                (ui.name_win_x + ui.name_text_x, ui.name_win_y + ui.name_text_y)
            } else {
                (ui.name_win_no_face_x + ui.name_text_no_face_x, ui.name_win_no_face_y + ui.name_text_no_face_y)
            };
            let nx = (sx + base_nx as f32 * scale_x).clamp(sx + 16.0, sx + bw - 80.0);
            let ny = (sy + base_ny as f32 * scale_y).clamp(sy + bh * 0.55, sy + bh - msg_px * 2.5);
            self.draw_text_styled(font, &sample.speaker, nx, ny, spk_px, 0.5, spk_col, outline, 2, 0, 1, 0);
        }
        if !sample.message.is_empty() {
            let tx = (wx + ui.msg_text_x as f32 * scale_x).clamp(sx + 16.0, sx + bw - 120.0);
            let ty = (wy + ui.msg_text_y as f32 * scale_y).clamp(sy + bh * 0.65, sy + bh - msg_px - 8.0);
            let mut mcol = argb_to_rgba(vm.db.char_color_argb(-1, -1), 1.0);
            if mcol[0] + mcol[1] + mcol[2] < 0.2 {
                mcol = [1.0, 1.0, 1.0, 1.0];
            }
            let msg_out = Some([
                ui.get_message_font(3).outline_r as f32 / 255.0,
                ui.get_message_font(3).outline_g as f32 / 255.0,
                ui.get_message_font(3).outline_b as f32 / 255.0,
                0.96,
            ]);
            self.draw_text_styled(font, &sample.message, tx, ty, msg_px, 0.4, mcol, msg_out, 2, 0, 1, 0);
        }
    }

    fn draw_help_chip(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let Some((raw_text, (anchor_x, anchor_y, anchor_w, anchor_h))) = &vm.hovered_help else {
            return;
        };
        let text = raw_text.trim();
        if text.is_empty() {
            return;
        }
        let sw = vm.db.screen_width as f32;
        let sh = vm.db.screen_height as f32;
        let ui = &vm.db.ui;
        let hspec = ui.help_font;
        let px = hspec.height.clamp(16, 26) as f32;
        let cs = hspec.char_spacing as f32;
        let tw = font.measure_text(text, px, cs);
        let pad_x = 12.0f32;
        let pad_y = 5.0f32;
        let box_w = tw + pad_x * 2.0;
        let box_h = (px + pad_y * 2.0).max(32.0);
        // Keep tooltip anchored centered over the hovered button rather than chasing the cursor.
        let btn_cx = anchor_x + anchor_w * 0.5;
        let bx = (btn_cx - box_w * 0.5).clamp(8.0, (sw - box_w - 8.0).max(8.0));
        let mut by = anchor_y - box_h - 4.0;
        if by < 8.0 {
            by = (anchor_y + anchor_h + 6.0).min((sh - box_h - 8.0).max(8.0));
        }

        // Use 9-slice HelpChip.spm when present.
        let hc_spm = ui.resolve_ui_spm(UiSpmKind::HelpChip);
        let mut drew_9slice = false;
        let a = ui.help_chip_anims;
        if a.iter().all(|&x| x >= 0) {
            let b0 = self.get_spm(&hc_spm).map(|m| m.get_bounds(a[0], -1)).unwrap_or_default();
            let b2 = self.get_spm(&hc_spm).map(|m| m.get_bounds(a[2], -1)).unwrap_or_default();
            let b6 = self.get_spm(&hc_spm).map(|m| m.get_bounds(a[6], -1)).unwrap_or_default();
            let b4 = self.get_spm(&hc_spm).map(|m| m.get_bounds(a[4], -1)).unwrap_or_default();
            if b0.width() > 0 && b0.height() > 0 && b4.width() > 0 && b4.height() > 0 {
                let lw = b0.width() as f32;
                let rw = b2.width().max(1) as f32;
                let th = (b0.height() as f32).min(box_h * 0.45);
                let bh = (b6.height().max(1) as f32).min(box_h * 0.45);
                let csy = th / b0.height().max(1) as f32;
                let mw = (box_w - lw - rw).max(4.0);
                let mh = (box_h - th - bh).max(2.0);
                let sx = mw / b4.width() as f32;
                let sy = mh / b4.height() as f32;
                let tiles: [(i32, f32, f32, f32, f32); 9] = [
                    (a[0], bx, by, 1.0, csy),
                    (a[1], bx + lw, by, sx, csy),
                    (a[2], bx + lw + mw, by, 1.0, csy),
                    (a[3], bx, by + th, 1.0, sy),
                    (a[4], bx + lw, by + th, sx, sy),
                    (a[5], bx + lw + mw, by + th, 1.0, sy),
                    (a[6], bx, by + th + mh, 1.0, csy),
                    (a[7], bx + lw, by + th + mh, sx, csy),
                    (a[8], bx + lw + mw, by + th + mh, 1.0, csy),
                ];
                for (anim, dx, dy, scx, scy) in tiles {
                    let bb = self.get_spm(&hc_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                    self.draw_spm(
                        &hc_spm,
                        anim,
                        -1,
                        0,
                        true,
                        dx - bb.left as f32 * scx,
                        dy - bb.top as f32 * scy,
                        scx,
                        scy,
                        0.0,
                        0.0,
                        0.0,
                        [1.0; 4],
                        [0.0; 4],
                        None,
                        false,
                        false,
                    );
                }
                drew_9slice = true;
            }
        }
        if !drew_9slice {
            self.batch.push_solid(bx - 2.0, by - 2.0, box_w + 4.0, box_h + 4.0, [0.18, 0.20, 0.26, 0.94]);
            self.batch.push_solid(bx, by, box_w, box_h, [0.08, 0.10, 0.15, 0.94]);
        }

        let tcol = argb_to_rgba(ui.help_chip_color, 1.0);
        let outline = Some([
            hspec.outline_r as f32 / 255.0,
            hspec.outline_g as f32 / 255.0,
            hspec.outline_b as f32 / 255.0,
            0.98,
        ]);
        self.draw_text_styled(
            font,
            text,
            bx + pad_x,
            by + (box_h - px) * 0.5,
            px,
            cs,
            tcol,
            outline,
            2,
            0,
            1,
            0,
        );
    }

    fn draw_menu_wallpaper(&mut self, vm: &NexasVm, wp_idx: usize) {
        let sw = vm.db.screen_width as f32;
        let sh = vm.db.screen_height as f32;
        // Composite the game's translucent menu wallpaper directly over the live scene
        // without drawing an opaque fallback box underneath.
        if let Some(wp) = vm.db.ui.get_menu_wallpaper(wp_idx) {
            if let Some((tex, _, _)) = self.get_or_load_texture(wp) {
                self.batch.push_rect(tex, BlendMode::Alpha, 0.0, 0.0, sw, sh, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                return;
            }
        }
        self.batch.push_solid(0.0, 0.0, sw, sh, [0.03, 0.05, 0.09, 0.86]);
    }

    /// Bottom-right native SoundBar (`SoundBar.spm` + `button.dat cat[9]`) shared across all ExtraMode screens.
    fn draw_extra_sound_bar(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let ui = &vm.db.ui;
        let sb_spm = ui.resolve_ui_spm(UiSpmKind::SoundBar);
        let (bar_x, bar_y, btns) = vm.sound_bar_rects(self);
        if ui.sound_bar_anim >= 0 {
            let bg_b = self.get_spm(&sb_spm).map(|m| m.get_bounds(ui.sound_bar_anim, -1)).unwrap_or_default();
            if bg_b.width() > 0 {
                self.draw_spm(&sb_spm, ui.sound_bar_anim, -1, 0, true, bar_x - bg_b.left as f32, bar_y - bg_b.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
            }
        }
        // Playing BGM title inside SoundBar
        let (cur_bgm, cur_sec, tot_sec) = vm
            .audio
            .lock()
            .map(|a| {
                let (c, t) = a.bgm_time_secs();
                (a.current_bgm_no(), c, t)
            })
            .unwrap_or((-1, 0, 0));
        // Playing BGM title inside SoundBar (only when SoundBar layout actually reserves a title zone
        // Draw BGM title text only when its anchor clears left-aligned transport controls
        // (for instance, Aonatsu places the previous-track button at x=15).
        let bgm_overlaps_transport = ui.sound_bar_buttons.iter().any(|b| {
            (b.x - ui.sound_bar_bgm_x).abs() < 48 && (b.y - ui.sound_bar_bgm_y).abs() < 18
        });
        if cur_bgm >= 0 && ui.sound_bar_bgm_x >= 0 && !bgm_overlaps_transport {
            if let Some(def) = vm.db.bgms.get(cur_bgm as usize) {
                let title = if !def.title.is_empty() {
                    def.title.as_str()
                } else {
                    def.file_base_name.as_str()
                };
                let bpx = ui.bgm_title_font.height.clamp(16, 24) as f32;
                let tx = bar_x + ui.sound_bar_bgm_x.max(12) as f32;
                let ty = bar_y + ui.sound_bar_bgm_y.clamp(4, 24) as f32;
                let bout_col = Some([
                    ui.bgm_title_font.outline_r as f32 / 255.0,
                    ui.bgm_title_font.outline_g as f32 / 255.0,
                    ui.bgm_title_font.outline_b as f32 / 255.0,
                    0.95,
                ]);
                self.draw_text_styled(
                    font,
                    title,
                    tx,
                    ty,
                    bpx,
                    0.5,
                    argb_to_rgba(ui.bgm_title_color, 1.0),
                    bout_col,
                    2,
                    0,
                    1,
                    0,
                );
            }
        }
        // Optional seek/progress gauge inside SoundBar (e.g. Ai Kiss sound_bar_gauge_anim=0)
        if ui.sound_bar_gauge_anim >= 0 && tot_sec > 0 {
            let gb = self.get_spm(&sb_spm).map(|m| m.get_bounds(ui.sound_bar_gauge_anim, -1)).unwrap_or_default();
            if gb.width() > 0 {
                let frac = (cur_sec as f32 / tot_sec.max(1) as f32).clamp(0.0, 1.0);
                self.draw_spm(&sb_spm, ui.sound_bar_gauge_anim, -1, 0, true, bar_x, bar_y, frac, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
            }
        }
        // Native MM:SS/MM:SS time digits using SoundBar.spm[sound_bar_time_anims[0..12]]
        if ui.sound_bar_time_anims[0] >= 0 && ui.sound_bar_time_anims[10] >= 0 && ui.sound_bar_time_anims[11] >= 0 {
            let time_str = format!(
                "{:02}:{:02}/{:02}:{:02}",
                (cur_sec / 60).min(99),
                cur_sec % 60,
                (tot_sec / 60).min(99),
                tot_sec % 60
            );
            let step = ui.sound_bar_time_spacing.clamp(8, 20) as f32;
            let slash_step = ui.sound_bar_slash_spacing.clamp(8, 20) as f32;
            let mut dx = bar_x + ui.sound_bar_time_x.max(200) as f32;
            let dy = bar_y + ui.sound_bar_time_y.clamp(8, 36) as f32;
            for ch in time_str.chars() {
                let idx = match ch {
                    '0'..='9' => Some((ch as u8 - b'0') as usize),
                    ':' => Some(10),
                    '/' => Some(11),
                    _ => None,
                };
                if let Some(ti) = idx {
                    let a = ui.sound_bar_time_anims[ti];
                    if a >= 0 {
                        self.draw_spm(&sb_spm, a, -1, 0, true, dx, dy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                    dx += if ch == '/' { slash_step } else if ch == ':' { step * 0.65 } else { step };
                }
            }
        }
        // Interactive transport buttons (<<, Play/Pause, Stop, >>, Loop1/All/Random)
        for &(_, rx, ry, rw, rh, anim, _) in &btns {
            let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
            let tint = if hov { [1.22, 1.22, 1.22, 1.0] } else { [1.0; 4] };
            let bb = self.get_spm(&sb_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
            self.draw_spm(&sb_spm, anim, -1, 0, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
        }
    }

    fn draw_right_scroll_bar(&mut self, vm: &NexasVm, ratio_top_to_bot: f32, thumb_frac: f32) {
        let ui = &vm.db.ui;
        let sw = vm.db.screen_width as f32;
        let sh = vm.db.screen_height as f32;
        let scr_spm = ui.resolve_ui_spm(UiSpmKind::ScrollBar);
        let sb_w = ui.bar_width.max(30) as f32;
        let sb_x = sw - sb_w;
        if ui.scroll_bar_bg_anim >= 0 {
            self.draw_spm(&scr_spm, ui.scroll_bar_bg_anim, -1, 0, true, sb_x, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
        }
        if ui.scroll_bar_top_anim >= 0 && ui.scroll_bar_mid_anim >= 0 && ui.scroll_bar_bot_anim >= 0 {
            let track_top = 60.0;
            let track_h = (sh - 120.0).max(100.0);
            let thumb_h = (track_h * thumb_frac.clamp(0.12, 1.0)).clamp(80.0, track_h);
            let thumb_y = track_top + (track_h - thumb_h) * ratio_top_to_bot.clamp(0.0, 1.0);
            let tb = self.get_spm(&scr_spm).map(|m| m.get_bounds(ui.scroll_bar_top_anim, -1)).unwrap_or_default();
            let mb = self.get_spm(&scr_spm).map(|m| m.get_bounds(ui.scroll_bar_mid_anim, -1)).unwrap_or_default();
            let bb = self.get_spm(&scr_spm).map(|m| m.get_bounds(ui.scroll_bar_bot_anim, -1)).unwrap_or_default();
            if tb.width() > 0 && mb.height() > 0 {
                let top_h = tb.height().max(4) as f32;
                let bot_h = bb.height().max(4) as f32;
                let mid_h = (thumb_h - top_h - bot_h).max(4.0);
                let mid_sy = mid_h / mb.height().max(1) as f32;
                self.draw_spm(&scr_spm, ui.scroll_bar_top_anim, -1, 0, true, sb_x, thumb_y - tb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                self.draw_spm(&scr_spm, ui.scroll_bar_mid_anim, -1, 0, true, sb_x, thumb_y + top_h - mb.top as f32 * mid_sy, 1.0, mid_sy, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                self.draw_spm(&scr_spm, ui.scroll_bar_bot_anim, -1, 0, true, sb_x, thumb_y + top_h + mid_h - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
            }
        }
        let scr_anim_cnt = self.get_spm(&scr_spm).map(|m| m.anims.len() as i32).unwrap_or(0);
        for (bi, b) in ui.scroll_bar_buttons.iter().skip(1).take(2).enumerate() {
            if b.anim_normal >= 0 {
                // Split ScrollBar.spm always stores Up=4, Down=5 even if legacy button.dat references 40/41.
                let anim = if ui.uses_split_ui_spms && b.anim_normal >= scr_anim_cnt && scr_anim_cnt >= 6 {
                    4 + bi as i32
                } else {
                    b.anim_normal
                };
                self.draw_spm(&scr_spm, anim, -1, 0, true, sb_x + b.x as f32, b.y as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
            }
        }
    }

    fn draw_native_overlay(&mut self, vm: &NexasVm, font: &mut FontSystem) {
        let sw = vm.db.screen_width as f32;
        let sh = vm.db.screen_height as f32;
        let ui = &vm.db.ui;

        match &vm.overlay {
            OverlayState::SystemMenu => {
                // SystemBar.spm / Interface.spm#66 docked along the bottom edge.
                self.batch.push_solid(0.0, 0.0, sw, sh, [0.02, 0.03, 0.06, 0.45]);
                let (_, _, btns) = vm.system_bar_rects(self);
                if !btns.is_empty() {
                    self.draw_bottom_system_bar(vm, None);
                } else {
                    // Minimal fallback only if game lacks SystemBar assets entirely
                    let labels = ["Save", "Load", "Config", "Title", "Resume"];
                    let bw = (sw * 0.22).clamp(220.0, 320.0);
                    let bh = (sh * 0.065).clamp(44.0, 62.0);
                    let x = (sw - bw) * 0.5;
                    let y0 = (sh - labels.len() as f32 * (bh + 12.0)) * 0.5;
                    for (i, lbl) in labels.iter().enumerate() {
                        let y = y0 + i as f32 * (bh + 12.0);
                        let hov = vm.mouse_x >= x && vm.mouse_x <= x + bw && vm.mouse_y >= y && vm.mouse_y <= y + bh;
                        self.batch.push_solid(x, y, bw, bh, if hov { [0.24, 0.42, 0.72, 0.95] } else { [0.09, 0.13, 0.22, 0.92] });
                        let tw = font.measure_text(lbl, 24.0, 1.0);
                        self.draw_text(font, lbl, x + (bw - tw) * 0.5, y + (bh - 24.0) * 0.5, 24.0, 1.0, [1.0; 4], Some([0.0, 0.0, 0.0, 0.85]), true);
                    }
                }
            }
            OverlayState::SaveMenu { page, tool_mode, move_src }
            | OverlayState::LoadMenu { page, tool_mode, move_src } => {
                let is_save = matches!(vm.overlay, OverlayState::SaveMenu { .. });
                // Config/menuwallpaper.txt: 0=BackLog, 1=SavePanel, 2=Save, 3=Load, 4=Config
                self.draw_menu_wallpaper(vm, if is_save { 2 } else { 3 });

                // Native TitleBar.spm
                let title_spm = ui.resolve_ui_spm(UiSpmKind::TitleBar);
                let tb_anim = ui.title_bar_anims[if is_save { 0 } else { 1 }];
                if tb_anim >= 0 {
                    let b = self.get_spm(&title_spm).map(|m| m.get_bounds(tb_anim, -1)).unwrap_or_default();
                    if b.width() > 0 {
                        self.draw_spm(&title_spm, tb_anim, -1, 0, true, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }

                // Native TabBar.spm background + ALL 16 Save tabs (1-10, AutoSave 1-2, QuickSave, Move, Delete, EditComment.)
                let tab_spm = ui.resolve_ui_spm(UiSpmKind::TabBar);
                let (tab_y, tab_rects) = vm.save_tab_rects(self);
                if ui.tab_bar_save_anim >= 0 {
                    let tb = self.get_spm(&tab_spm).map(|m| m.get_bounds(ui.tab_bar_save_anim, -1)).unwrap_or_default();
                    if tb.width() > 0 {
                        let sx = (sw / tb.width() as f32).max(1.0);
                        self.draw_spm(&tab_spm, ui.tab_bar_save_anim, -1, 0, true, -tb.left as f32, tab_y - tb.top as f32, sx, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }
                let new_spm = ui.resolve_ui_spm(UiSpmKind::NewIcon);
                let show_new_icon = vm.config_opt("adv_disp_2", 1) != 0;
                let per_page = ui.save_slot_count.clamp(1, 12) as usize;
                let last_saved_tab: Option<usize> = vm.persistent.last_saved_slot.map(|s| {
                    if s >= 144 {
                        12
                    } else if s >= 120 {
                        10 + ((s - 120) / per_page).min(1)
                    } else {
                        (s / per_page).min(9)
                    }
                });
                if !tab_rects.is_empty() {
                    for &(p, rx, ry, rw, rh, anim_on, anim_off, _) in &tab_rects {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let active = if p < 13 {
                            *page == p
                        } else {
                            (*tool_mode == SaveToolMode::Move && p == 13)
                                || (*tool_mode == SaveToolMode::Delete && p == 14)
                                || (*tool_mode == SaveToolMode::EditComment && p == 15)
                        };
                        let anim = if active || hov {
                            if anim_on >= 0 { anim_on } else { anim_off }
                        } else if anim_off >= 0 {
                            anim_off
                        } else {
                            anim_on
                        };
                        if anim >= 0 {
                            let bb = self.get_spm(&tab_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                            let tint = if hov && !active { [1.2, 1.2, 1.2, 1.0] } else { [1.0; 4] };
                            self.draw_spm(&tab_spm, anim, -1, 0, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                        }
                        // Draw NEW. badge cleanly perched on the TOP edge of the TabBar tab (matches Seifuku & Nekura savemenu.jpg.)
                        if show_new_icon && last_saved_tab == Some(p) {
                            let nb = self.get_spm(&new_spm).map(|m| m.get_bounds(0, -1)).unwrap_or_default();
                            if nb.width() > 0 && nb.height() > 0 {
                                let n_anim = if p == 12 { 1 } else { 0 };
                                let nbb = self.get_spm(&new_spm).map(|m| m.get_bounds(n_anim, -1)).unwrap_or(nb);
                                self.draw_spm(
                                    &new_spm,
                                    n_anim,
                                    -1,
                                    vm.clock_ms as i64,
                                    true,
                                    rx + rw * 0.5 - (nbb.left + nbb.right) as f32 * 0.5,
                                    ry - nbb.height() as f32 * 0.55 - nbb.top as f32,
                                    1.0,
                                    1.0,
                                    0.0,
                                    0.0,
                                    0.0,
                                    [1.0; 4],
                                    [0.0; 4],
                                    None,
                                    false,
                                    false,
                                );
                            }
                        }
                    }
                } else {
                    let tab_w = (sw * 0.072).clamp(72.0, 125.0);
                    for p in 0..10 {
                        let tx = 28.0 + p as f32 * (tab_w + 6.0);
                        let col = if *page == p { [0.28, 0.50, 0.82, 0.92] } else { [0.10, 0.14, 0.22, 0.78] };
                        self.batch.push_solid(tx, tab_y, tab_w, 36.0, col);
                        let lbl = format!("{}", p + 1);
                        let tw = font.measure_text(&lbl, 20.0, 1.0);
                        self.draw_text(font, &lbl, tx + (tab_w - tw) * 0.5, tab_y + 7.0, 20.0, 1.0, [1.0; 4], None, true);
                    }
                }

                // Native Save.spm slots at EXACT button.dat coordinates
                let save_spm = ui.resolve_ui_spm(UiSpmKind::Save);
                let rects = vm.save_slot_rects(per_page);
                let msg_px = ui.save_msg_font.height.clamp(16, 24) as f32;
                let time_px = ui.save_time_font.height.clamp(14, 21) as f32;

                for (i, (rx, ry, rw, rh)) in rects.into_iter().enumerate() {
                    let slot = page * per_page + i;
                    let is_move_src = *move_src == Some(slot);
                    let meta_opt = vm.saves.get_slot_meta(slot);
                    let is_protected = meta_opt.as_ref().is_some_and(|m| m.protected);
                    let hov = is_move_src
                        || (vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh);
                    // Save.spm[4] ("マーキング時") is the protected/locked key icon; only use it when protected.
                    let slot_anim = if is_protected && ui.save_slot_mark_anim >= 0 {
                        ui.save_slot_mark_anim
                    } else {
                        ui.save_slot_normal_anim
                    };
                    let mut drew_slot_spm = false;
                    if slot_anim >= 0 {
                        let sb = self.get_spm(&save_spm).map(|m| m.get_bounds(slot_anim, -1)).unwrap_or_default();
                        if sb.width() > 0 && sb.height() > 0 {
                            let tint = if is_move_src {
                                [1.0, 0.92, 0.55, 1.0]
                            } else if hov {
                                [1.06, 1.09, 1.14, 1.0]
                            } else {
                                [1.0; 4]
                            };
                            self.draw_spm(&save_spm, slot_anim, -1, 0, true, rx - sb.left as f32, ry - sb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                            drew_slot_spm = true;
                        }
                    }
                    if !drew_slot_spm {
                        let bg = if hov { [0.22, 0.36, 0.62, 0.92] } else { [0.09, 0.12, 0.20, 0.88] };
                        self.batch.push_solid(rx, ry, rw, rh, bg);
                    }

                    // Draw native SPM slot number digits (normal / auto / quick)
                    let num_base_off = if *page >= 10 && ui.uses_split_ui_spms { 10 } else { 0 };
                    let display_num = if *page >= 12 {
                        (i + 1) % 100
                    } else if *page >= 10 {
                        ((page - 10) * per_page + i + 1) % 100
                    } else {
                        (slot + 1) % 100
                    };
                    if ui.save_num_normal_anims[0] >= 0 {
                        let d10 = display_num / 10;
                        let d1 = display_num % 10;
                        if d10 == 0 && ui.save_num_x1 > 0 {
                            let a = ui.save_num_normal_anims[d1] + num_base_off;
                            if a >= 0 {
                                self.draw_spm(&save_spm, a, -1, 0, true, rx + ui.save_num_x1 as f32, ry + 10.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        } else {
                            let a10 = ui.save_num_normal_anims[d10] + num_base_off;
                            let a1 = ui.save_num_normal_anims[d1] + num_base_off;
                            if a10 >= 0 {
                                self.draw_spm(&save_spm, a10, -1, 0, true, rx + ui.save_num_x10 as f32, ry + 10.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                            if a1 >= 0 {
                                self.draw_spm(&save_spm, a1, -1, 0, true, rx + ui.save_num_x1_2 as f32, ry + 10.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        }
                    }

                    let tx = rx + ui.save_thumb_x.max(8) as f32;
                    let ty = ry + ui.save_thumb_y.max(8) as f32;
                    let tw = ui.save_thumb_w.clamp(64, 400) as f32;
                    let th = ui.save_thumb_h.clamp(48, 260) as f32;
                    let text_col_x = (tx + tw + 16.0).min(rx + rw - 160.0);
                    let text_col_w = (rx + rw - text_col_x - 16.0).max(140.0);

                    if let Some(meta) = meta_opt {
                        if let Some((tex, _, _)) = self.get_or_load_save_thumb(&vm.saves, slot) {
                            self.batch.push_rect(tex, BlendMode::Alpha, tx, ty, tw, th, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                        } else {
                            self.batch.push_solid(tx, ty, tw, th, [0.14, 0.18, 0.26, 0.9]);
                        }
                        if ui.save_thumb_frame_anim >= 0 {
                            let fb = self.get_spm(&save_spm).map(|m| m.get_bounds(ui.save_thumb_frame_anim, -1)).unwrap_or_default();
                            if fb.width() > 0 && fb.height() > 0 {
                                // Frame SPM is authored around (0,0)..(tw,th) with negative outer border padding.
                                self.draw_spm(&save_spm, ui.save_thumb_frame_anim, -1, 0, true, tx, ty, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        }
                        let msg_col = argb_to_rgba(ui.save_comment_color, 1.0);
                        let msg_out_lvl = if ui.save_msg_font.outline == 0 { 0 } else { 1 };
                        let msg_out_col = if msg_out_lvl > 0 { Some([0.0, 0.0, 0.0, 0.90]) } else { None };
                        let time_out_lvl = if ui.save_time_font.outline == 0 { 0 } else { 1 };
                        let time_out_col = if time_out_lvl > 0 { Some([0.0, 0.0, 0.0, 0.90]) } else { None };

                        // Optional Event / Chapter Title along top bar of populated slot (e.g. Aonatsu.)
                        if ui.save_show_event_name && !meta.event_name.is_empty() {
                            let ev_x = rx + ui.save_event_x.clamp(36, (rw - 120.0) as i32) as f32;
                            let ev_y = ry + ui.save_event_y.clamp(2, 24) as f32;
                            self.draw_text_styled(font, &meta.event_name, ev_x, ev_y, time_px, 0.5, msg_col, msg_out_col, msg_out_lvl, 0, 1, 0);
                        }

                        let rel_mx = (ui.save_msg_x as f32).clamp(tw + 16.0, (rw - 110.0).max(tw + 16.0));
                        let rel_my = (ui.save_msg_y as f32).clamp(24.0, (rh - msg_px * 2.4 - 24.0).max(24.0));
                        let mx = (rx + rel_mx).max(text_col_x - 4.0);
                        let my = ry + rel_my;
                        let body = if !meta.custom_comment.is_empty() {
                            meta.custom_comment.clone()
                        } else if !meta.message_excerpt.is_empty() {
                            meta.message_excerpt.clone()
                        } else {
                            meta.speaker.clone()
                        };
                        let max_lines = ui.save_msg_lines.clamp(2, 3) as usize;
                        let mut lines: Vec<String> = Vec::with_capacity(max_lines);
                        let mut cur = String::new();
                        let mut w_acc = 0.0f32;
                        for ch in body.chars() {
                            if ch == '\n' {
                                lines.push(std::mem::take(&mut cur));
                                w_acc = 0.0;
                                if lines.len() >= max_lines { break; }
                                continue;
                            }
                            let cw = font.measure_char(ch, msg_px) + 0.5;
                            if w_acc + cw > text_col_w && !cur.is_empty() {
                                lines.push(std::mem::take(&mut cur));
                                w_acc = 0.0;
                                if lines.len() >= max_lines { break; }
                            }
                            w_acc += cw;
                            cur.push(ch);
                        }
                        if !cur.is_empty() && lines.len() < max_lines {
                            lines.push(cur);
                        }
                        let line_gap = if max_lines >= 3 { 4.0 } else { 6.0 };
                        for (li, ltxt) in lines.iter().enumerate() {
                            self.draw_text_styled(font, ltxt, mx, my + li as f32 * (msg_px + line_gap), msg_px, 0.5, msg_col, msg_out_col, msg_out_lvl, 0, 1, 0);
                        }
                        // Player Name line when system.dat specifies save_player_x/y (e.g. Seifuku: "Lya Thirex" at 315,150.)
                        if ui.save_player_x > 0 && ui.save_player_y > 0 && !meta.player_name.is_empty() {
                            let plx = (rx + ui.save_player_x as f32).max(text_col_x - 4.0);
                            let ply = ry + (ui.save_player_y as f32).clamp(rel_my + msg_px * 1.5, rh - time_px * 2.0 - 12.0);
                            self.draw_text_styled(font, &meta.player_name, plx, ply, time_px, 0.5, msg_col, msg_out_col, msg_out_lvl, 0, 1, 0);
                        }
                        let tmx = (rx + (ui.save_time_x as f32).clamp(tw + 16.0, (rw - 170.0).max(tw + 16.0))).max(text_col_x - 4.0);
                        let max_tmy = (rh - time_px - 10.0).max(24.0);
                        let tmy = ry + (ui.save_time_y as f32).clamp(rel_my + msg_px, max_tmy);
                        self.draw_text_styled(font, &meta.timestamp_str, tmx, tmy, time_px, 0.5, argb_to_rgba(ui.save_time_color, 1.0), time_out_col, time_out_lvl, 0, 1, 0);

                        // NEW. badge on TOP-LEFT CORNER of the saved slot's thumbnail (exact match to Seifuku & Nekura savemenu.jpg.)
                        if show_new_icon && vm.persistent.last_saved_slot == Some(slot) {
                            let n_anim = if slot >= 144 { 1 } else { 0 };
                            let nb = self.get_spm(&new_spm).map(|m| m.get_bounds(n_anim, -1)).unwrap_or_default();
                            if nb.width() > 0 && nb.height() > 0 {
                                self.draw_spm(
                                    &new_spm,
                                    n_anim,
                                    -1,
                                    vm.clock_ms as i64,
                                    true,
                                    tx - 14.0 - nb.left as f32,
                                    ty + 14.0 - nb.top as f32,
                                    1.0,
                                    1.0,
                                    0.0,
                                    0.0,
                                    0.0,
                                    [1.0; 4],
                                    [0.0; 4],
                                    None,
                                    false,
                                    false,
                                );
                            } else {
                                self.batch.push_solid(tx - 6.0, ty + 8.0, 56.0, 22.0, [0.95, 0.25, 0.45, 0.96]);
                                self.draw_text(font, "NEW!", tx, ty + 11.0, 15.0, 1.0, [1.0; 4], None, false);
                            }
                        }
                    } else {
                        let mut drew_nodata = false;
                        if ui.save_no_data_anim >= 0 {
                            let nb = self.get_spm(&save_spm).map(|m| m.get_bounds(ui.save_no_data_anim, -1)).unwrap_or_default();
                            if nb.width() > 0 && nb.height() > 0 {
                                let sx = tw / nb.width() as f32;
                                let sy = th / nb.height() as f32;
                                self.draw_spm(&save_spm, ui.save_no_data_anim, -1, 0, true, tx - nb.left as f32 * sx, ty - nb.top as f32 * sy, sx, sy, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                drew_nodata = true;
                            }
                        }
                        if !drew_nodata {
                            self.batch.push_solid(tx, ty, tw, th, [0.06, 0.08, 0.14, 0.78]);
                        }
                        if ui.save_thumb_frame_anim >= 0 {
                            let fb = self.get_spm(&save_spm).map(|m| m.get_bounds(ui.save_thumb_frame_anim, -1)).unwrap_or_default();
                            if fb.width() > 0 && fb.height() > 0 {
                                self.draw_spm(&save_spm, ui.save_thumb_frame_anim, -1, 0, true, tx, ty, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        }
                        // Empty-slot text on right side (`<< NO DATA >>` and protect hint).
                        let nd_lbl = "<< NO DATA >>";
                        let rel_mx = (ui.save_msg_x as f32).clamp(tw + 14.0, (rw - 120.0).max(tw + 14.0));
                        let rel_my = (ui.save_msg_y as f32).clamp(24.0, (rh - msg_px * 2.4 - 20.0).max(24.0));
                        let mx = (rx + rel_mx).max(text_col_x - 4.0);
                        let my = ry + rel_my;
                        let out_lvl = if ui.save_msg_font.outline == 0 { 0 } else { 1 };
                        let out_col = if out_lvl > 0 { Some([0.0, 0.0, 0.0, 0.90]) } else { None };
                        let nd_px = (msg_px * 1.05).clamp(17.0, 24.0);
                        let nd_w = font.measure_text(nd_lbl, nd_px, 0.5);
                        let nd_x = if ui.save_slot_w < 500 {
                            mx + ((text_col_w - nd_w) * 0.5).max(0.0)
                        } else {
                            mx
                        };
                        self.draw_text_styled(font, nd_lbl, nd_x, my, nd_px, 0.5, argb_to_rgba(ui.no_data_color, 1.0), out_col, out_lvl, 0, 1, 0);
                        let hint_px = if ui.save_slot_w < 500 {
                            (time_px * 0.92).clamp(13.0, 17.0)
                        } else {
                            (time_px * 0.86).clamp(13.0, 18.0)
                        };
                        let hint_col = [0.35, 0.88, 1.0, 0.96];
                        if ui.save_slot_w < 500 {
                            let h1 = "※ホイールクリックで";
                            let h2 = "データ保護";
                            let w1 = font.measure_text(h1, hint_px, 0.5);
                            let w2 = font.measure_text(h2, hint_px, 0.5);
                            let hy1 = my + nd_px + 14.0;
                            self.draw_text_styled(font, h1, mx + ((text_col_w - w1) * 0.5).max(0.0), hy1, hint_px, 0.5, hint_col, out_col, out_lvl, 0, 1, 0);
                            self.draw_text_styled(font, h2, mx + ((text_col_w - w2) * 0.5).max(0.0), hy1 + hint_px + 4.0, hint_px, 0.5, hint_col, out_col, out_lvl, 0, 1, 0);
                        } else {
                            let hint_y = ry + (ui.save_time_y as f32).clamp(rel_my + msg_px + 12.0, rh - hint_px - 12.0);
                            self.draw_text_styled(font, "※ホイールクリックでデータ保護", mx, hint_y, hint_px, 0.5, hint_col, out_col, out_lvl, 0, 1, 0);
                        }
                    }
                }
                // Dock bottom SystemBar with Save (0) or Load (1) dimmed as active
                self.draw_bottom_system_bar(vm, Some(if is_save { 0 } else { 1 }));
            }
            OverlayState::BackLog { scroll } => {
                // Config/menuwallpaper.txt: index 0 = BackLog
                self.draw_menu_wallpaper(vm, 0);
                let bkl_spm = ui.resolve_ui_spm(UiSpmKind::BackLog);

                let rows = vm.backlog_visible_rows(*scroll, self);
                let total = vm.backlog.len();
                let visible_cnt = rows.len().max(1);
                let px = ui.get_message_font(3).height.clamp(22, 34) as f32;
                let line_step = px + (ui.get_message_font(3).line_spacing.clamp(8, 24) as f32 * 0.65);
                let voice_x = ui.backlog_voice_x.clamp(16, (sw as i32) / 3) as f32;
                let text_x = ui.backlog_text_x.clamp(200, (sw as i32) / 2) as f32;

                let draw_3part_v = |this: &mut Self, spm_name: &str, anims: [i32; 3], x: f32, y: f32, h: f32| -> bool {
                    if anims[0] < 0 || anims[1] < 0 || anims[2] < 0 {
                        return false;
                    }
                    let tb = this.get_spm(spm_name).map(|m| m.get_bounds(anims[0], -1)).unwrap_or_default();
                    let mb = this.get_spm(spm_name).map(|m| m.get_bounds(anims[1], -1)).unwrap_or_default();
                    let bb = this.get_spm(spm_name).map(|m| m.get_bounds(anims[2], -1)).unwrap_or_default();
                    if tb.width() <= 0 || mb.height() <= 0 {
                        return false;
                    }
                    let top_h = tb.height().max(4) as f32;
                    let bot_h = bb.height().max(4) as f32;
                    let mid_h = (h - top_h - bot_h).max(2.0);
                    let mid_sy = mid_h / mb.height().max(1) as f32;
                    this.draw_spm(spm_name, anims[0], -1, 0, true, x, y - tb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    this.draw_spm(spm_name, anims[1], -1, 0, true, x, y + top_h - mb.top as f32 * mid_sy, 1.0, mid_sy, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    this.draw_spm(spm_name, anims[2], -1, 0, true, x, y + top_h + mid_h - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    true
                };

                let ff_b = if ui.backlog_face_frame_anim >= 0 {
                    self.get_spm(&bkl_spm).map(|m| m.get_bounds(ui.backlog_face_frame_anim, -1)).unwrap_or_default()
                } else {
                    Default::default()
                };

                for (idx, y, row_h) in rows {
                    let Some(entry) = vm.backlog.get(idx) else {
                        continue;
                    };
                    let row_hov = vm.mouse_y >= y && vm.mouse_y < y + row_h && vm.mouse_x < sw - ui.bar_width.max(30) as f32 - 8.0;
                    let hov_voice = row_hov && vm.mouse_x >= voice_x && vm.mouse_x < text_x && !entry.voice_id.is_empty();
                    let hov_text = row_hov && vm.mouse_x >= text_x && entry.snapshot.is_some();

                    // Left voice + face 3-part native BackLog.spm box
                    let v_anims = if hov_voice && ui.backlog_voice_cursor_anims[0] >= 0 {
                        ui.backlog_voice_cursor_anims
                    } else {
                        ui.backlog_voice_anims
                    };
                    let drew_v = draw_3part_v(self, &bkl_spm, v_anims, voice_x, y, row_h);
                    // Right dialogue text 3-part native BackLog.spm box (clicking triggers QuickJump.)
                    let t_anims = if hov_text && ui.backlog_text_cursor_anims[0] >= 0 {
                        ui.backlog_text_cursor_anims
                    } else {
                        ui.backlog_text_anims
                    };
                    let drew_t = draw_3part_v(self, &bkl_spm, t_anims, text_x, y, row_h);
                    if !drew_v && !drew_t {
                        // Games without 3-part BackLog boxes (e.g. Ai Kiss, Aonatsu) render a clean
                        // translucent divider line directly over their MenuWallpaper (NO generic dark box.)
                        let line_x = (text_x - 24.0).max(48.0);
                        let line_w = (sw - ui.bar_width.max(30) as f32 - line_x - 36.0).max(240.0);
                        if row_hov {
                            self.batch.push_solid(line_x, y, line_w, row_h, [1.0, 1.0, 1.0, 0.14]);
                        }
                        self.batch.push_solid(line_x, y, line_w, 2.0, [1.0, 1.0, 1.0, 0.65]);
                    }

                    // Voice replay icon centered at (voice_x + backlog_voice_icon_x, row center)
                    if !entry.voice_id.is_empty() && ui.backlog_voice_icon_anim >= 0 {
                        let vx = voice_x + ui.backlog_voice_icon_x.clamp(20, 140) as f32;
                        let vy = y + row_h * 0.5;
                        self.draw_spm(&bkl_spm, ui.backlog_voice_icon_anim, -1, vm.clock_ms as i64, true, vx, vy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }

                    // Zoomed square face portrait + FaceFrame centered at (voice_x + backlog_face_x, row center)
                    if !entry.face_file.is_empty() {
                        let native_fdim = if ff_b.height() > 0 { ff_b.height() as f32 } else { 180.0 };
                        let fdim = (row_h - 12.0).min(native_fdim).max(64.0);
                        let face_cx = voice_x + ui.backlog_face_x.max(60) as f32;
                        let fx = (face_cx - fdim * 0.5).clamp(voice_x + 48.0, text_x - fdim - 8.0);
                        let fy = y + (row_h - fdim) * 0.5;
                        if ui.backlog_face_frame_anim >= 0 && ff_b.width() > 0 {
                            let sx = fdim / ff_b.width() as f32;
                            let sy = fdim / ff_b.height().max(1) as f32;
                            self.draw_spm(&bkl_spm, ui.backlog_face_frame_anim, -1, 0, true, fx - ff_b.left as f32 * sx, fy - ff_b.top as f32 * sy, sx, sy, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                        if let Some((tex, tw, th)) = self.get_or_load_texture(&entry.face_file) {
                            let inner = (fdim - 4.0).max(32.0);
                            let sc = (inner / tw.max(1) as f32).min(inner / th.max(1) as f32);
                            let dw = tw as f32 * sc;
                            let dh = th as f32 * sc;
                            self.batch.push_rect(tex, BlendMode::Alpha, fx + (fdim - dw) * 0.5, fy + (fdim - dh) * 0.5, dw, dh, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                        }
                    }

                    let msg_x = text_x + ui.backlog_msg_x.max(12) as f32;
                    let max_line_w = (sw - ui.bar_width.max(30) as f32 - msg_x - 36.0).max(260.0);
                    let char_col = argb_to_rgba(vm.db.char_color_argb(entry.char_no, -1), 1.0);
                    let col_lum = char_col[0] * 0.3 + char_col[1] * 0.59 + char_col[2] * 0.11;
                    let out_col = if col_lum > 0.85 {
                        Some([0.05, 0.10, 0.18, 0.94])
                    } else {
                        Some([1.0, 1.0, 1.0, 0.96])
                    };

                    // Word-aware up-to-3-line wrapping with collapsed spaces (zero double spaces.)
                    let clean_txt = entry.text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let mut lines_out: Vec<String> = Vec::new();
                    let mut cur_line = String::new();
                    let mut cur_w = 0.0f32;
                    let chars: Vec<char> = clean_txt.chars().collect();
                    let mut ci = 0usize;
                    while ci < chars.len() && lines_out.len() < 3 {
                        let ch = chars[ci];
                        if ch.is_ascii_alphanumeric() || ch == '\'' || ch == '-' {
                            let mut wend = ci;
                            let mut word = String::new();
                            let mut ww = 0.0f32;
                            while wend < chars.len()
                                && (chars[wend].is_ascii_alphanumeric()
                                    || matches!(chars[wend], '\'' | '-' | '.' | ',' | '!' | '?' | ';' | ':' | '"'))
                            {
                                word.push(chars[wend]);
                                ww += font.measure_char(chars[wend], px) + 1.0;
                                wend += 1;
                            }
                            if !cur_line.is_empty() && cur_w + ww > max_line_w {
                                lines_out.push(std::mem::take(&mut cur_line));
                                cur_w = 0.0;
                                if lines_out.len() >= 3 { break; }
                            }
                            cur_line.push_str(&word);
                            cur_w += ww;
                            ci = wend;
                        } else {
                            let cw = font.measure_char(ch, px) + 1.0;
                            if !cur_line.is_empty() && cur_w + cw > max_line_w && !is_kinsoku_head_prohibited(ch) {
                                lines_out.push(std::mem::take(&mut cur_line));
                                cur_w = 0.0;
                                if lines_out.len() >= 3 { break; }
                                if ch == ' ' { ci += 1; continue; }
                            }
                            if cur_line.is_empty() && ch == ' ' { ci += 1; continue; }
                            cur_line.push(ch);
                            cur_w += cw;
                            ci += 1;
                        }
                    }
                    if !cur_line.is_empty() && lines_out.len() < 3 {
                        lines_out.push(cur_line);
                    }

                    // Vertically center speaker and text block inside the row.
                    let has_spk = !entry.speaker.is_empty();
                    let total_lines = usize::from(has_spk) + lines_out.len();
                    let block_h = if total_lines > 0 {
                        (total_lines - 1) as f32 * line_step + px
                    } else {
                        px
                    };
                    let mut ty = y + ((row_h - block_h) * 0.5).max(8.0);
                    if has_spk {
                        let spk = format!("{}{}{}", ui.backlog_prefix, entry.speaker, ui.backlog_suffix);
                        self.draw_text_styled(font, &spk, msg_x, ty, px, 1.0, char_col, out_col, 2, 0, 1, 0);
                        ty += line_step;
                    }
                    let body_col = if entry.char_no >= 0 { char_col } else { [1.0, 1.0, 1.0, 1.0] };
                    let body_out = if entry.char_no >= 0 { out_col } else { Some([0.05, 0.10, 0.18, 0.94]) };
                    for ltxt in &lines_out {
                        self.draw_text_styled(font, ltxt, msg_x, ty, px, 1.0, body_col, body_out, 2, 0, 1, 0);
                        ty += line_step;
                    }
                }

                // ScrollBar.spm on right edge.
                let max_scroll = total.saturating_sub(visible_cnt).max(1);
                let ratio = 1.0 - (*scroll as f32 / max_scroll as f32).clamp(0.0, 1.0);
                let thumb_frac = visible_cnt as f32 / total.max(visible_cnt) as f32;
                self.draw_right_scroll_bar(vm, ratio, thumb_frac);
                // Dock bottom SystemBar.
                self.draw_bottom_system_bar(vm, None);
            }
            OverlayState::ConfigMenu { tab } => {
                // Config/menuwallpaper.txt: index 4 = Config
                self.draw_menu_wallpaper(vm, 4);
                let cur_tab = (*tab).min(8);

                // Native TitleBar[2]
                let title_spm = ui.resolve_ui_spm(UiSpmKind::TitleBar);
                if ui.title_bar_anims[2] >= 0 {
                    let b = self.get_spm(&title_spm).map(|m| m.get_bounds(ui.title_bar_anims[2], -1)).unwrap_or_default();
                    if b.width() > 0 {
                        self.draw_spm(&title_spm, ui.title_bar_anims[2], -1, 0, true, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }

                // Native Config.spm panel background FIRST (some split SPMs cover behind TabBar.)
                let cfg_spm = ui.resolve_ui_spm(UiSpmKind::Config);
                let slider_spm = ui.resolve_ui_spm(UiSpmKind::Slider);
                let panel_y = vm.config_panel_y(self);
                let cfg_anim = ui.config_menu_anims[cur_tab];
                let mut drew_native_cfg = false;
                if cfg_anim >= 0 {
                    let cb = self.get_spm(&cfg_spm).map(|m| m.get_bounds(cfg_anim, -1)).unwrap_or_default();
                    if cb.width() > 0 && cb.height() > 0 {
                        self.draw_spm(&cfg_spm, cfg_anim, -1, 0, true, 0.0, panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        drew_native_cfg = true;
                    }
                }

                // Native TabBar.spm Config tabs (buttons 16..27)
                let tab_spm = ui.resolve_ui_spm(UiSpmKind::TabBar);
                let (tab_y, cfg_tabs) = vm.config_tab_rects(self);
                if ui.tab_bar_config_anim >= 0 {
                    let tb = self.get_spm(&tab_spm).map(|m| m.get_bounds(ui.tab_bar_config_anim, -1)).unwrap_or_default();
                    if tb.width() > 0 {
                        let sx = (sw / tb.width() as f32).max(1.0);
                        self.draw_spm(&tab_spm, ui.tab_bar_config_anim, -1, 0, true, -tb.left as f32, tab_y - tb.top as f32, sx, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }
                for &(t_idx, rx, ry, rw, rh, anim_on, anim_off) in &cfg_tabs {
                    let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                    let active = t_idx == cur_tab;
                    let anim = if active || hov {
                        if anim_on >= 0 { anim_on } else { anim_off }
                    } else if anim_off >= 0 {
                        anim_off
                    } else {
                        anim_on
                    };
                    if anim >= 0 {
                        let bb = self.get_spm(&tab_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                        let tint = if hov && !active { [1.2, 1.2, 1.2, 1.0] } else { [1.0; 4] };
                        self.draw_spm(&tab_spm, anim, -1, 0, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                    }
                }

                // Render ALL native Config controls (radios, checkboxes, sliders, test buttons, voice tabs, portraits, buttonex)
                if drew_native_cfg {
                    // Live ADV Display Sample preview on tab 0 (exact box from system.dat.)
                    if cur_tab == 0 {
                        self.draw_adv_sample_preview(vm, font, panel_y);
                    }

                    // SOUND Tab (tab 4): Draw selected Character Voice Portrait Card (`voicetab.dat` -> CharSound01..07.png.)
                    // BEFORE drawing cat[28][4..8] controls so speaker test / ON-OFF / char slider sit cleanly ON TOP of the portrait.
                    if cur_tab == 4 {
                        if let Some(vt) = vm.db.voice_tabs.get(vm.cfg_voice_tab).or_else(|| vm.db.voice_tabs.first()) {
                            let portrait_anim = if vt.anim_normal >= 0 { vt.anim_normal } else { vt.anim_unknown };
                            if portrait_anim >= 0 {
                                self.draw_spm(
                                    &cfg_spm,
                                    portrait_anim,
                                    -1,
                                    0,
                                    true,
                                    ui.voice_tab_x as f32,
                                    ui.voice_tab_y as f32 + panel_y,
                                    1.0,
                                    1.0,
                                    0.0,
                                    0.0,
                                    0.0,
                                    [1.0; 4],
                                    [0.0; 4],
                                    None,
                                    false,
                                    false,
                                );
                            }
                        }
                    }

                    // KEYBOARD (tab 5), MOUSE (tab 6), TOUCH (tab 7), GAMEPAD (tab 8):
                    // Render right-side Command Palette (`button.dat` via `Command.spm` or `Interface.spm[command_anim_base]`)
                    // + Keyboard keys (`KeyboardButton.spm`) + assigned Command slots.
                    if (5..=8).contains(&cur_tab) {
                        let cmd_spm = ui.resolve_ui_spm(UiSpmKind::Command);
                        let cmd_base = ui.command_anim_base;
                        if self.get_spm(&cmd_spm).is_some() {
                            // Right 4x7 Command Palette grid (works for both split Command.spm and Aonatsu Interface.spm.)
                            for b in &ui.command_list_buttons {
                                let cmd_id = b.anim_normal - cmd_base;
                                if b.anim_normal >= 0 && cmd_id > 0 {
                                    let disabled = (cur_tab == 6 && (23..=25).contains(&cmd_id))
                                        || (cur_tab == 7 && cmd_id == 22);
                                    let selected = vm.cfg_selected_cmd > 0 && vm.cfg_selected_cmd == cmd_id;
                                    let bg_tint = if disabled {
                                        [0.32, 0.36, 0.40, 1.0]
                                    } else if selected {
                                        [1.25, 0.92, 0.45, 1.0]
                                    } else {
                                        [1.0; 4]
                                    };
                                    self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, bg_tint, [0.0; 4], None, false, false);
                                    self.draw_spm(&cmd_spm, b.anim_normal, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                }
                            }
                            if cur_tab == 5 {
                                // KEYBOARD Tab: 82 keys from `button.dat` via `KeyboardButton.spm` + keycommand.dat.
                                let kb_spm = ui.resolve_ui_spm(UiSpmKind::KeyboardButton);
                                if let Some(sec) = ui.config_sections.get(17) {
                                    let mut hovered_key_cmd: Option<(f32, f32, i32)> = None;
                                    for (ki, b) in sec.iter().take(82).enumerate() {
                                        if b.anim_normal < 0 {
                                            continue;
                                        }
                                        let ca = vm.effective_keyboard_cmd(ki);
                                        let kb = self.get_spm(&kb_spm).map(|m| m.get_bounds(b.anim_normal, -1)).unwrap_or_default();
                                        let rx = b.x as f32 + kb.left as f32;
                                        let ry = b.y as f32 + panel_y + kb.top as f32;
                                        let hov = vm.mouse_x >= rx
                                            && vm.mouse_x <= rx + kb.width().max(40) as f32
                                            && vm.mouse_y >= ry
                                            && vm.mouse_y <= ry + kb.height().max(40) as f32;
                                        if hov && ca > 0 {
                                            hovered_key_cmd = Some((b.x as f32, b.y as f32 + panel_y, ca));
                                        }
                                        // Highlight keys with assigned commands vs unassigned keys
                                        let tint = if hov {
                                            [1.22, 1.22, 1.22, 1.0]
                                        } else if ca > 0 {
                                            [1.0, 1.0, 1.0, 1.0]
                                        } else {
                                            [0.82, 0.86, 0.90, 0.92]
                                        };
                                        self.draw_spm(
                                            &kb_spm,
                                            b.anim_normal,
                                            -1,
                                            0,
                                            true,
                                            b.x as f32,
                                            b.y as f32 + panel_y,
                                            1.0,
                                            1.0,
                                            0.0,
                                            0.0,
                                            0.0,
                                            tint,
                                            [0.0; 4],
                                            None,
                                            false,
                                            false,
                                        );
                                        if ca > 0 {
                                            self.batch.push_solid(
                                                b.x as f32 + kb.right as f32 - 11.0,
                                                b.y as f32 + panel_y + kb.top as f32 + 4.0,
                                                7.0,
                                                7.0,
                                                [1.0, 0.92, 0.42, 0.95],
                                            );
                                        }
                                    }
                                    // Show assigned command badge cleanly when hovering an assigned key
                                    if let Some((kx, ky, ca)) = hovered_key_cmd {
                                        let bx = (kx + 36.0).min(sw - 120.0);
                                        let by = (ky - 88.0).max(panel_y + 12.0);
                                        self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, bx, by, 0.82, 0.82, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                        self.draw_spm(&cmd_spm, cmd_base + ca, -1, 0, true, bx, by, 0.82, 0.82, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                    }
                                }
                            } else if cur_tab == 6 {
                                // MOUSE button & gesture command slots (`sec[18][11..19]`)
                                if let Some(sec) = ui.config_sections.get(18) {
                                    for (si, b) in sec.iter().skip(11).take(8).enumerate() {
                                        let ca = vm.effective_mouse_cmd(si);
                                        self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                        if ca > 0 {
                                            self.draw_spm(&cmd_spm, cmd_base + ca, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                        }
                                    }
                                }
                            } else if cur_tab == 7 {
                                // TOUCH PANEL 10 gesture command slots (`sec[19][1..11]`)
                                let dim_all = !vm.touch_gestures_enabled();
                                let slot_tint = if dim_all { [0.55, 0.60, 0.65, 0.85] } else { [1.0; 4] };
                                if let Some(sec) = ui.config_sections.get(19) {
                                    for (si, b) in sec.iter().skip(1).take(10).enumerate() {
                                        let ca = vm.effective_touch_cmd(si);
                                        self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, slot_tint, [0.0; 4], None, false, false);
                                        if ca > 0 {
                                            self.draw_spm(&cmd_spm, cmd_base + ca, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, slot_tint, [0.0; 4], None, false, false);
                                        }
                                    }
                                }
                            } else if cur_tab == 8 {
                                // GAMEPAD 15 button command slots (`sec[20][1..16]`)
                                let dim_all = vm.config_opt("gamepad_disable", 0) != 0;
                                let slot_tint = if dim_all { [0.55, 0.60, 0.65, 0.85] } else { [1.0; 4] };
                                if let Some(sec) = ui.config_sections.get(20) {
                                    for (si, b) in sec.iter().skip(1).take(15).enumerate() {
                                        let ca = vm.effective_gamepad_cmd(si);
                                        self.draw_spm(&cmd_spm, cmd_base, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, slot_tint, [0.0; 4], None, false, false);
                                        if ca > 0 {
                                            self.draw_spm(&cmd_spm, cmd_base + ca, -1, 0, true, b.x as f32, b.y as f32 + panel_y, 1.0, 1.0, 0.0, 0.0, 0.0, slot_tint, [0.0; 4], None, false, false);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    let controls = vm.config_tab_controls(cur_tab, self);
                    for item in &controls {
                        let hov = vm.mouse_x >= item.rx
                            && vm.mouse_x <= item.rx + item.rw
                            && vm.mouse_y >= item.ry
                            && vm.mouse_y <= item.ry + item.rh;
                        match item.kind {
                            ConfigControlKind::Slider | ConfigControlKind::CharVoiceSlider => {
                                if item.anim_off >= 0 {
                                    self.draw_spm(&slider_spm, item.anim_off, -1, 0, true, item.x, item.y, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                }
                                if item.anim_cursor >= 0 {
                                    self.draw_spm(&slider_spm, item.anim_cursor, -1, 0, true, item.x + item.slider_w, item.y, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                }
                                if item.anim_on >= 0 {
                                    let pad = 16.0f32.min(item.slider_w * 0.15);
                                    let kx = item.x + pad + (item.slider_w - pad * 2.0).max(1.0) * item.slider_val.clamp(0.0, 1.0);
                                    let tint = if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] };
                                    self.draw_spm(&slider_spm, item.anim_on, -1, 0, true, kx, item.y, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                                }
                            }
                            ConfigControlKind::Radio { .. }
                            | ConfigControlKind::ButtonEx { .. }
                            | ConfigControlKind::Language { .. }
                            | ConfigControlKind::Checkbox
                            | ConfigControlKind::VoiceTab { .. }
                            | ConfigControlKind::SystemVoice { .. }
                            | ConfigControlKind::CharVoiceToggle { .. } => {
                                let (anim, tint) = if item.active {
                                    let a = if item.anim_on >= 0 { item.anim_on } else { item.anim_off };
                                    (a, if hov { [1.10, 1.10, 1.10, 1.0] } else { [1.0; 4] })
                                } else if hov && item.anim_cursor >= 0 {
                                    (item.anim_cursor, [1.0; 4])
                                } else {
                                    let a = if item.anim_off >= 0 { item.anim_off } else { item.anim_on };
                                    (a, if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] })
                                };
                                if anim >= 0 {
                                    self.draw_spm(&cfg_spm, anim, -1, 0, true, item.x, item.y, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                                }
                            }
                            ConfigControlKind::TestButton { .. }
                            | ConfigControlKind::CharVoiceTest
                            | ConfigControlKind::FontCycle { .. }
                            | ConfigControlKind::StaticButton => {
                                let (anim, tint) = if hov && item.anim_cursor >= 0 {
                                    (item.anim_cursor, [1.0; 4])
                                } else {
                                    let a = if item.anim_on >= 0 { item.anim_on } else { item.anim_off };
                                    (a, if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] })
                                };
                                if anim >= 0 {
                                    self.draw_spm(&cfg_spm, anim, -1, 0, true, item.x, item.y, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                                }
                            }
                            ConfigControlKind::FontColorDropdown => {}
                        }
                    }

                    // Draw active font label, "文字色" dropdown label, & live sample text on MESSAGE tab (tab 3) using configstring.dat.
                    if cur_tab == 3 {
                        let fname = font.active_font_name().to_owned();
                        let fpx = (ui.help_font.height.clamp(18, 26)) as f32;
                        let fw = font.measure_text(&fname, fpx, 0.5);
                        let (fx, fy) = if let Some(cs1) = ui.config_strings.get(1) {
                            (cs1.x as f32 - fw * 0.5, cs1.y as f32 + panel_y - fpx * 0.5)
                        } else if let Some(b) = ui.config_sections.get(10).and_then(|s| s.get(1)) {
                            (b.x as f32 - fw * 0.5, b.y as f32 + panel_y - fpx * 0.5)
                        } else {
                            (sw * 0.32 - fw * 0.5, panel_y + 185.0)
                        };
                        self.draw_text_styled(
                            font,
                            &fname,
                            fx,
                            fy,
                            fpx,
                            0.5,
                            [1.0, 1.0, 1.0, 1.0],
                            Some([0.0, 0.0, 0.0, 0.96]),
                            2,
                            0,
                            1,
                            0,
                        );

                        // Active label for the font-color dropdown from config_strings[2].
                        if let Some(cs2) = ui.config_strings.get(2) {
                            let mut dd_names: Vec<String> = vec!["その他".to_owned()];
                            for ch in vm.db.chars.iter().take(7) {
                                if !ch.name.is_empty() {
                                    dd_names.push(ch.name.clone());
                                }
                            }
                            let sel_label = dd_names
                                .get(vm.cfg_font_color_idx)
                                .map(String::as_str)
                                .unwrap_or("その他");
                            let sw_dd = font.measure_text(sel_label, fpx, 0.5);
                            self.draw_text_styled(
                                font,
                                sel_label,
                                cs2.x as f32 - sw_dd * 0.5,
                                cs2.y as f32 + panel_y - fpx * 0.5,
                                fpx,
                                0.5,
                                [1.0, 1.0, 1.0, 1.0],
                                Some([0.0, 0.0, 0.0, 0.96]),
                                2,
                                0,
                                1,
                                0,
                            );

                            // Open native FontColorDropDownList.png popup if expanded.
                            if vm.cfg_font_color_open {
                                let dd_x = cs2.x as f32;
                                let item_h = 36.0f32;
                                let base_dy = cs2.y as f32 + panel_y + 36.0;
                                let fl = ui.font_color_list_anims;
                                for (di, label) in dd_names.iter().enumerate() {
                                    let iy = base_dy + di as f32 * item_h;
                                    let anim = if di == 0 {
                                        fl[0]
                                    } else if di + 1 == dd_names.len() {
                                        fl[2]
                                    } else {
                                        fl[1]
                                    };
                                    if anim >= 0 {
                                        self.draw_spm(&cfg_spm, anim, -1, 0, true, dd_x, iy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                    } else {
                                        self.batch.push_solid(dd_x - 160.0, iy - 18.0, 320.0, item_h, [0.95, 0.98, 1.0, 0.96]);
                                    }
                                    let hov_row = vm.mouse_x >= dd_x - 200.0
                                        && vm.mouse_x <= dd_x + 200.0
                                        && vm.mouse_y >= iy - 18.0
                                        && vm.mouse_y < iy + 18.0;
                                    if hov_row && fl[2] >= 0 {
                                        self.draw_spm(&cfg_spm, fl[2] + 1, -1, 0, true, dd_x, iy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                    }
                                    let lw = font.measure_text(label, fpx * 0.9, 0.5);
                                    self.draw_text_styled(font, label, dd_x - lw * 0.5, iy - fpx * 0.45, fpx * 0.9, 0.5, [1.0; 4], Some([0.0, 0.0, 0.0, 0.95]), 2, 0, 1, 0);
                                }
                            }
                        }

                        // Live MESSAGE sample text preview using live font, bold, outline, shadow, grad, and RGB sliders.
                        // Draw ONE active sample line centered neatly inside the bottom-left rounded sample box.
                        if let Some(cs0) = ui.config_strings.first() {
                            let base_spec = ui.get_message_font(3);
                            let spx = base_spec.height.clamp(18, 30) as f32;
                            let sx = cs0.x as f32;
                            let sy = (cs0.y as f32 + panel_y + 18.0).min(sh - 122.0);
                            let rgb_r = (vm.config_opt("msg_rgb_26", 100) as f32 / 100.0).clamp(0.15, 1.0);
                            let rgb_g = (vm.config_opt("msg_rgb_27", 100) as f32 / 100.0).clamp(0.15, 1.0);
                            let rgb_b = (vm.config_opt("msg_rgb_28", 100) as f32 / 100.0).clamp(0.15, 1.0);
                            let outline_lvl = vm.config_opt("msg_outline", ui.default_font_outline.clamp(0, 2));
                            let shadow_lvl = vm.config_opt("msg_shadow", ui.default_font_shadow.clamp(0, 2));
                            let bold_lvl = vm.config_opt("msg_bold", ui.default_font_bold.clamp(0, 2));
                            let grad_t = vm.config_opt("msg_grad", ui.default_font_grad.clamp(0, 3));
                            let raw_char = argb_to_rgba(vm.db.char_color_argb(0, -1), 1.0);
                            let mut text_col = [raw_char[0] * rgb_r, raw_char[1] * rgb_g, raw_char[2] * rgb_b, 1.0];
                            let mut out_rgba = [
                                base_spec.outline_r as f32 / 255.0,
                                base_spec.outline_g as f32 / 255.0,
                                base_spec.outline_b as f32 / 255.0,
                                0.94,
                            ];
                            // If both fill and outline are white on the white sample box, ensure crisp legibility
                            let fill_lum = text_col[0] * 0.3 + text_col[1] * 0.59 + text_col[2] * 0.11;
                            let out_lum = out_rgba[0] * 0.3 + out_rgba[1] * 0.59 + out_rgba[2] * 0.11;
                            if fill_lum > 0.82 && out_lum > 0.82 {
                                out_rgba = [0.06, 0.38, 0.52, 0.96];
                                if outline_lvl == 0 {
                                    text_col = [0.14 * rgb_r, 0.30 * rgb_g, 0.42 * rgb_b, 1.0];
                                }
                            }
                            let sample_txt = ui
                                .adv_sample
                                .sample_messages
                                .iter()
                                .find(|s| !s.is_empty())
                                .map(|s| s.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| ui.adv_sample.message.as_str());
                            if !sample_txt.is_empty() {
                                self.draw_text_styled(
                                    font,
                                    sample_txt,
                                    sx,
                                    sy,
                                    spx,
                                    1.0,
                                    text_col,
                                    Some(out_rgba),
                                    outline_lvl,
                                    shadow_lvl,
                                    bold_lvl,
                                    grad_t,
                                );
                            }
                        }
                    }
                } else {
                    // Fallback only if game has no Config.spm panel
                    let panel_x = sw * 0.14;
                    let panel_w = sw * 0.72;
                    let slider_x = panel_x + panel_w * 0.42;
                    let slider_w = panel_w * 0.46;
                    let row_h = (sh * 0.072).clamp(48.0, 72.0);
                    let y0 = sh * 0.16;
                    let cfg = &vm.persistent.config;
                    let rows: [(&str, f32); 8] = [
                        ("Window Opacity", cfg.window_alpha as f32 / 32.0),
                        ("Text Speed", cfg.text_speed as f32 / 32.0),
                        ("Auto Speed", cfg.auto_speed as f32 / 32.0),
                        ("Master Volume", cfg.master_vol),
                        ("BGM Volume", cfg.bgm_vol),
                        ("SE Volume", cfg.se_vol),
                        ("Voice Volume", cfg.voice_vol),
                        ("System Volume", cfg.sys_vol),
                    ];
                    for (i, (label, val)) in rows.iter().enumerate() {
                        let y = y0 + i as f32 * row_h;
                        self.batch.push_solid(panel_x, y, panel_w, row_h - 8.0, [0.07, 0.10, 0.17, 0.84]);
                        self.draw_text(font, label, panel_x + 24.0, y + 12.0, 22.0, 1.0, [1.0; 4], None, true);
                        let sy = y + (row_h - 8.0) * 0.5 - 6.0;
                        self.batch.push_solid(slider_x, sy, slider_w, 12.0, [0.16, 0.22, 0.34, 0.95]);
                        self.batch.push_solid(slider_x, sy, slider_w * val.clamp(0.0, 1.0), 12.0, [0.30, 0.62, 0.96, 0.98]);
                    }
                }

                // Dock bottom SystemBar with CONFIG (2) dimmed as active (matching Windows PC.)
                self.draw_bottom_system_bar(vm, Some(2));
            }
            OverlayState::PlayerNameMenu {
                active_field,
                seiza_open,
            } => {
                let pn = &ui.player_name;
                let pn_spm = ui.resolve_ui_spm(UiSpmKind::PlayerName);
                let (fields, ok_rect, def_rect, title_rect, seiza_rects) = vm.player_name_rects(self);

                // Background frame (PlayerName.spm anim 3 = NameChangeBase.png)
                let mut drew_frame = false;
                if let Some(m) = self.get_spm(&pn_spm) {
                    let fb = m.get_bounds(3, 0);
                    if fb.width() > 0 && fb.height() > 0 {
                        let fx = pn.frame_pos.0.max(0) as f32;
                        let fy = pn.frame_pos.1.max(0) as f32;
                        self.draw_spm(
                            &pn_spm,
                            3,
                            0,
                            0,
                            true,
                            fx,
                            fy,
                            1.0,
                            1.0,
                            0.0,
                            0.0,
                            0.0,
                            [1.0; 4],
                            [0.0; 4],
                            None,
                            false,
                            false,
                        );
                        drew_frame = true;
                    }
                }
                if !drew_frame {
                    self.batch.push_solid(0.0, 0.0, sw, sh, [0.08, 0.10, 0.16, 1.0]);
                    self.batch.push_solid(24.0, 24.0, sw - 48.0, sh - 88.0, [0.96, 0.97, 0.99, 1.0]);
                    self.draw_text(
                        font,
                        "PLAYER NAME / INFO",
                        sw * 0.08,
                        sh * 0.11,
                        (sh * 0.055).clamp(32.0, 62.0),
                        1.5,
                        [0.14, 0.18, 0.28, 1.0],
                        None,
                        false,
                    );
                }

                // Draw fields 0..3 (Last, First, Zodiak/Nick)
                let scale_h = sh / 1080.0;
                let text_px = (54.0 * scale_h).clamp(28.0, 60.0);
                let blink_on = ((vm.clock_ms as u64) / 500) % 2 == 0;
                let fallback_labels = ["Last", "First", "Nick"];

                for (i, &(fx, fy, fw, fh)) in fields.iter().enumerate() {
                    let hov = !*seiza_open
                        && vm.mouse_x >= fx
                        && vm.mouse_x <= fx + fw
                        && vm.mouse_y >= fy
                        && vm.mouse_y <= fy + fh;
                    let is_active = *active_field == i;
                    if drew_frame && pn.btn_pos[i].0 >= 0 {
                        if is_active || hov {
                            // Frame 1 = NameChangeActiveLine.png cyan underline highlight
                            self.draw_spm(
                                &pn_spm,
                                4 + i as i32,
                                1,
                                0,
                                true,
                                fx,
                                fy,
                                1.0,
                                1.0,
                                0.0,
                                0.0,
                                0.0,
                                [1.0; 4],
                                [0.0; 4],
                                None,
                                false,
                                false,
                            );
                        }
                    } else {
                        let border = if is_active || hov {
                            [0.14, 0.74, 0.86, 1.0]
                        } else {
                            [0.65, 0.82, 0.88, 1.0]
                        };
                        self.batch.push_solid(fx, fy + fh - 4.0, fw, 4.0, border);
                        self.batch.push_solid(fx, fy + 2.0, fw, 2.0, border);
                        self.draw_text(
                            font,
                            fallback_labels[i],
                            fx + 10.0,
                            fy + (fh - 28.0) * 0.5,
                            28.0,
                            0.5,
                            [0.14, 0.70, 0.84, 1.0],
                            None,
                            false,
                        );
                    }

                    let val = &vm.player_names[i];
                    let text_off_x = if drew_frame {
                        if i == 2 { 150.0 } else { 134.0 }
                    } else {
                        96.0
                    };
                    let tx = fx + text_off_x;
                    let ty = fy + (fh - text_px) * 0.44;
                    let end_x = self.draw_text(
                        font,
                        val,
                        tx,
                        ty,
                        text_px,
                        1.0,
                        [0.38, 0.38, 0.40, 1.0],
                        None,
                        false,
                    );
                    if is_active
                        && !*seiza_open
                        && !(i == 2 && pn.has_seiza_dropdown)
                        && blink_on
                    {
                        self.batch.push_solid(
                            end_x + 4.0,
                            ty + 2.0,
                            3.0,
                            text_px,
                            [0.14, 0.74, 0.86, 0.95],
                        );
                    }
                }

                // START. / OK button (PlayerName.spm anim 8: frame 0 = normal, frame 1 = hover)
                let (ox, oy, ow, oh) = ok_rect;
                let hov_ok = !*seiza_open
                    && vm.mouse_x >= ox
                    && vm.mouse_x <= ox + ow
                    && vm.mouse_y >= oy
                    && vm.mouse_y <= oy + oh;
                if drew_frame && pn.btn_ok_pos.0 >= 0 {
                    self.draw_spm(
                        &pn_spm,
                        8,
                        if hov_ok { 1 } else { 0 },
                        0,
                        true,
                        ox,
                        oy,
                        1.0,
                        1.0,
                        0.0,
                        0.0,
                        0.0,
                        [1.0; 4],
                        [0.0; 4],
                        None,
                        false,
                        false,
                    );
                } else {
                    let bg = if hov_ok {
                        [0.18, 0.80, 0.92, 1.0]
                    } else {
                        [0.52, 0.88, 0.94, 1.0]
                    };
                    self.batch.push_solid(ox, oy, ow, oh, bg);
                    let tw = font.measure_text("START!", 42.0, 2.0);
                    self.draw_text(
                        font,
                        "START!",
                        ox + (ow - tw) * 0.5,
                        oy + (oh - 42.0) * 0.5,
                        42.0,
                        2.0,
                        [1.0; 4],
                        None,
                        false,
                    );
                }

                // Optional Default / Title buttons (anim 7 / anim 9)
                if let Some((dx, dy, dw, dh)) = def_rect {
                    let hov = !*seiza_open
                        && vm.mouse_x >= dx
                        && vm.mouse_x <= dx + dw
                        && vm.mouse_y >= dy
                        && vm.mouse_y <= dy + dh;
                    if drew_frame {
                        self.draw_spm(&pn_spm, 7, if hov { 1 } else { 0 }, 0, true, dx, dy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }
                if let Some((tx, ty, tw, th)) = title_rect {
                    let hov = !*seiza_open
                        && vm.mouse_x >= tx
                        && vm.mouse_x <= tx + tw
                        && vm.mouse_y >= ty
                        && vm.mouse_y <= ty + th;
                    if drew_frame {
                        self.draw_spm(&pn_spm, 9, if hov { 1 } else { 0 }, 0, true, tx, ty, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }

                // Zodiac (Seiza) 2x6 dropdown overlay (NameChangeSeiza.png + 12 localized labels)
                if *seiza_open && !seiza_rects.is_empty() {
                    let gx = seiza_rects[0].1;
                    let gy = seiza_rects[0].2 - 11.0;
                    // Subtle backdrop shadow + native NameChangeSeiza.png
                    self.batch.push_solid(gx - 8.0, gy - 6.0, 579.0, 582.0, [0.05, 0.14, 0.20, 0.24]);
                    self.batch.push_solid(gx - 4.0, gy - 4.0, 571.0, 578.0, [0.98, 0.99, 1.0, 0.98]);
                    let drew_seiza_spm = if let Some(m) = self.get_spm(&pn_spm) {
                        m.get_bounds(10, 0).width() > 0
                    } else {
                        false
                    };
                    if drew_seiza_spm {
                        self.draw_spm(
                            &pn_spm,
                            10,
                            0,
                            0,
                            true,
                            gx,
                            gy,
                            1.0,
                            1.0,
                            0.0,
                            0.0,
                            0.0,
                            [1.0; 4],
                            [0.0; 4],
                            None,
                            false,
                            false,
                        );
                    }
                    let opts = zodiac_options(&pn.defaults[2]);
                    let z_px = (32.0 * scale_h).clamp(20.0, 36.0);
                    for &(si, rx, ry, rw, rh) in &seiza_rects {
                        let hov = vm.mouse_x >= rx
                            && vm.mouse_x <= rx + rw
                            && vm.mouse_y >= ry
                            && vm.mouse_y <= ry + rh;
                        let is_sel = vm.player_names[2] == opts[si];
                        if hov || is_sel {
                            self.batch.push_solid(
                                rx + 4.0,
                                ry + 4.0,
                                rw - 8.0,
                                rh - 8.0,
                                if hov {
                                    [0.12, 0.72, 0.86, 0.88]
                                } else {
                                    [0.18, 0.78, 0.90, 0.45]
                                },
                            );
                        } else if !drew_seiza_spm {
                            self.batch.push_solid(rx, ry, rw, rh, [0.85, 0.95, 0.98, 0.95]);
                        }
                        let lbl = opts[si];
                        let lw = font.measure_text(lbl, z_px, 0.5);
                        let tcol = if hov {
                            [1.0, 1.0, 1.0, 1.0]
                        } else {
                            [0.16, 0.42, 0.52, 1.0]
                        };
                        self.draw_text(
                            font,
                            lbl,
                            rx + (rw - lw) * 0.5,
                            ry + (rh - z_px) * 0.48,
                            z_px,
                            0.5,
                            tcol,
                            None,
                            false,
                        );
                    }
                }
            }
            OverlayState::CheckWindow { anim_idx, prompt, action } => {
                // Keep the parent menu visible behind CheckWindow (exact Windows NeXAS modal behavior.)
                if matches!(action, crate::scene::CheckWindowAction::ConfirmPlayerName) {
                    let pn_spm = ui.resolve_ui_spm(UiSpmKind::PlayerName);
                    if let Some(m) = self.get_spm(&pn_spm) {
                        if m.get_bounds(3, 0).width() > 0 {
                            self.draw_spm(&pn_spm, 3, 0, 0, true, ui.player_name.frame_pos.0.max(0) as f32, ui.player_name.frame_pos.1.max(0) as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                }
                self.batch.push_solid(0.0, 0.0, sw, sh, [0.0, 0.0, 0.0, 0.18]);
                let cx = if ui.check_win_x > 0 { ui.check_win_x as f32 } else { sw * 0.5 };
                let cy = if ui.check_win_y > 0 { ui.check_win_y as f32 } else { sh * 0.5 };
                let cw_spm = ui.resolve_ui_spm(UiSpmKind::CheckWindow);
                let mut drew_spm = false;
                if *anim_idx >= 0 {
                    let b = self.get_spm(&cw_spm).map(|m| m.get_bounds(*anim_idx, -1)).unwrap_or_default();
                    if b.width() > 0 {
                        // CheckWindow.spm artwork is origin-centered around (0,0) and already contains native YES/NO graphics.
                        self.draw_spm(&cw_spm, *anim_idx, -1, 0, true, cx, cy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        drew_spm = true;
                    }
                }
                if drew_spm {
                    let (yes_r, no_r, yes_anim, no_anim) = vm.check_window_button_rects(self);
                    let hov_yes = vm.mouse_x >= yes_r.0 && vm.mouse_x <= yes_r.0 + yes_r.2 && vm.mouse_y >= yes_r.1 && vm.mouse_y <= yes_r.1 + yes_r.3;
                    let hov_no = vm.mouse_x >= no_r.0 && vm.mouse_x <= no_r.0 + no_r.2 && vm.mouse_y >= no_r.1 && vm.mouse_y <= no_r.1 + no_r.3;
                    if hov_yes && yes_anim >= 0 {
                        let b = self.get_spm(&cw_spm).map(|m| m.get_bounds(yes_anim, -1)).unwrap_or_default();
                        self.draw_spm(&cw_spm, yes_anim, -1, 0, true, yes_r.0 - b.left as f32, yes_r.1 - b.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                    if hov_no && no_anim >= 0 {
                        let b = self.get_spm(&cw_spm).map(|m| m.get_bounds(no_anim, -1)).unwrap_or_default();
                        self.draw_spm(&cw_spm, no_anim, -1, 0, true, no_r.0 - b.left as f32, no_r.1 - b.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                    // `"次回からは確認しない"` checkbox from button.dat cat[13][2].
                    if NexasVm::check_window_has_checkbox(action) {
                        if let Some((rx, ry, rw, rh, dx, dy, anim_on, anim_off, anim_cur)) =
                            vm.check_window_checkbox_rect(self)
                        {
                            let hov_chk = vm.mouse_x >= rx
                                && vm.mouse_x <= rx + rw
                                && vm.mouse_y >= ry
                                && vm.mouse_y <= ry + rh;
                            if hov_chk && anim_cur >= 0 {
                                self.draw_spm(&cw_spm, anim_cur, -1, 0, true, dx, dy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                            let box_anim = if vm.check_win_dont_ask { anim_on } else { anim_off };
                            if box_anim >= 0 {
                                self.draw_spm(&cw_spm, box_anim, -1, 0, true, dx, dy, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        }
                    }
                } else {
                    self.batch.push_solid(cx - 280.0, cy - 110.0, 560.0, 220.0, [0.08, 0.12, 0.22, 0.96]);
                    let tw = font.measure_text(prompt, 26.0, 1.0);
                    self.draw_text(font, prompt, cx - tw * 0.5, cy - 56.0, 26.0, 1.0, [1.0; 4], None, true);
                    self.batch.push_solid(cx - 210.0, cy + 28.0, 170.0, 56.0, [0.22, 0.52, 0.84, 0.96]);
                    self.draw_text(font, "YES", cx - 150.0, cy + 43.0, 24.0, 1.0, [1.0; 4], None, true);
                    self.batch.push_solid(cx + 40.0, cy + 28.0, 170.0, 56.0, [0.46, 0.20, 0.24, 0.96]);
                    self.draw_text(font, "NO", cx + 108.0, cy + 43.0, 24.0, 1.0, [1.0; 4], None, true);
                }
            }
            OverlayState::MessageBox { text } => {
                self.batch.push_solid(0.0, 0.0, sw, sh, [0.0, 0.0, 0.0, 0.65]);
                let cx = sw * 0.5;
                let cy = sh * 0.5;
                let mb_spm = ui.resolve_ui_spm(UiSpmKind::MessageBox);
                let mut drew_mb = false;
                if ui.msg_box_anim >= 0 {
                    let b = self.get_spm(&mb_spm).map(|m| m.get_bounds(ui.msg_box_anim, -1)).unwrap_or_default();
                    if b.width() > 0 {
                        self.draw_spm(&mb_spm, ui.msg_box_anim, -1, 0, true, cx - b.left as f32 - b.width() as f32 * 0.5, cy - b.top as f32 - b.height() as f32 * 0.5, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        drew_mb = true;
                    }
                }
                if !drew_mb {
                    self.batch.push_solid(cx - 320.0, cy - 90.0, 640.0, 180.0, [0.08, 0.12, 0.22, 0.96]);
                }
                let tw = font.measure_text(text, 24.0, 1.0);
                self.draw_text(font, text, cx - tw * 0.5, cy - 16.0, 24.0, 1.0, [1.0; 4], Some([0.0, 0.0, 0.0, 0.85]), true);
            }
            OverlayState::ExtraMode { mode, char_tab, cg_page, consta_story, hide_ui, viewing_cg } => {
                if let Some((entry_idx, var_idx)) = viewing_cg {
                    self.batch.push_solid(0.0, 0.0, sw, sh, [0.0, 0.0, 0.0, 1.0]);
                    if let Some(entry) = vm.db.cg_mode_full.get(*entry_idx) {
                        if let Some(&vis_no) = entry.visual_nos.get(*var_idx) {
                            if let Some(v) = vm.db.visuals.get(vis_no as usize) {
                                if let Some((tex, _, _)) = self.get_or_load_visual_composite(
                                    &v.base_file,
                                    &v.parts_file,
                                    v.parts_x,
                                    v.parts_y,
                                ) {
                                    self.batch.push_rect(tex, BlendMode::Alpha, 0.0, 0.0, sw, sh, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                                }
                            }
                        }
                    }
                    return;
                }
                let em = &ui.extra_mode;
                let now_ms = vm.clock_ms as i64;
                // Background visual from system.dat (e.g. visual[1527] on Seifuku, visual[600/612/614] on Ai Kiss) or MenuWallpaper
                let bg_vis = match *mode {
                    1 => em.music_bg_vis,
                    2 => em.replay_bg_vis,
                    3 => em.event_bg_vis,
                    4 if vm.db.consta_mode_bg_vis >= 0 => vm.db.consta_mode_bg_vis,
                    _ => em.cg_bg_vis,
                };
                let mut drew_bg = false;
                if bg_vis >= 0 {
                    if let Some(v) = vm.db.visuals.get(bg_vis as usize) {
                        if !v.base_file.eq_ignore_ascii_case("VISUAL_BLACK.png") {
                            if let Some((tex, _, _)) = self.get_or_load_texture(&v.base_file) {
                                self.batch.push_rect(tex, BlendMode::Alpha, 0.0, 0.0, sw, sh, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                                drew_bg = true;
                            }
                        }
                    }
                }
                if !drew_bg {
                    if let Some((tex, _, _)) = self.get_or_load_texture("VISUAL_EXTRA.png") {
                        self.batch.push_solid(0.0, 0.0, sw, sh, [1.0, 1.0, 1.0, 1.0]);
                        self.batch.push_rect(tex, BlendMode::Alpha, 0.0, 0.0, sw, sh, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                        drew_bg = true;
                    }
                }
                if !drew_bg {
                    self.draw_menu_wallpaper(vm, 1);
                }
                if *hide_ui {
                    return;
                }

                // Native TitleBar.spm (3=CG, 4=Music, 5=Replay, 6=Event, 7=Chara/Consta)
                let title_spm = ui.resolve_ui_spm(UiSpmKind::TitleBar);
                let tb_a = ui.title_bar_anims[(3 + *mode).min(7)];
                if tb_a >= 0 {
                    let b = self.get_spm(&title_spm).map(|m| m.get_bounds(tb_a, -1)).unwrap_or_default();
                    if b.width() > 0 {
                        self.draw_spm(&title_spm, tb_a, -1, now_ms, true, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                }

                // Native ExtraModeBar.spm mode switcher buttons (CG / Music / Replay / Consta)
                let ex_bar_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeBar);
                let ex_tabs = vm.extra_mode_tab_rects(self);
                if !ex_tabs.is_empty() {
                    for &(t_idx, rx, ry, rw, rh, anim_on, anim_off, _) in &ex_tabs {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let anim = if *mode == t_idx || hov {
                            if anim_on >= 0 { anim_on } else { anim_off }
                        } else if anim_off >= 0 {
                            anim_off
                        } else {
                            anim_on
                        };
                        if anim >= 0 {
                            let bb = self.get_spm(&ex_bar_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                            self.draw_spm(&ex_bar_spm, anim, -1, now_ms, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                } else {
                    self.batch.push_solid(24.0, 20.0, 180.0, 46.0, if *mode == 0 { [0.28, 0.52, 0.86, 0.96] } else { [0.10, 0.14, 0.24, 0.85] });
                    self.draw_text(font, "CG GALLERY", 44.0, 32.0, 22.0, 1.0, [1.0; 4], None, true);
                    self.batch.push_solid(214.0, 20.0, 180.0, 46.0, if *mode == 1 { [0.28, 0.52, 0.86, 0.96] } else { [0.10, 0.14, 0.24, 0.85] });
                    self.draw_text(font, "MUSIC", 268.0, 32.0, 22.0, 1.0, [1.0; 4], None, true);
                }

                let btn_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeButton);
                let tab_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeTabButton);
                let tab_sel_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeTabSelectButton);
                if *mode == 0 {
                    // Left character tabs using ExtraModeTabButton.spm / ExtraModeTabSelectButton.spm.
                    for (ti, rx, ry, rw, rh) in vm.extra_mode_char_tab_rects(self) {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let spm_to_use = if *char_tab == ti || hov { &tab_sel_spm } else { &tab_spm };
                        let bb = self.get_spm(spm_to_use).map(|m| m.get_bounds(ti as i32, -1)).unwrap_or_default();
                        if bb.width() >= 24 && bb.height() >= 24 {
                            self.draw_spm(spm_to_use, ti as i32, -1, now_ms, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        } else if em.cg_tab_count > 1 && bb.width() == 0 {
                            let bg = if *char_tab == ti || hov { [0.16, 0.72, 0.86, 0.92] } else { [0.10, 0.16, 0.28, 0.80] };
                            self.batch.push_solid(rx, ry, rw, rh, bg);
                            self.draw_text(font, &format!("TAB {}", ti + 1), rx + 24.0, ry + (rh - 24.0) * 0.5, 24.0, 1.0, [1.0; 4], None, true);
                        }
                    }

                    // CG grid at exact system.dat coordinates with CGThumbnailFrame around ALL tiles
                    let cols = em.cg_cols.max(1) as usize;
                    let rows = em.cg_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let entries = vm.extra_mode_cg_entries_for_tab(*char_tab);
                    let tb = self.get_spm(&btn_spm).map(|m| m.get_bounds(em.cg_thumb_anim, -1)).unwrap_or_default();
                    let cw = if tb.width() > 0 { tb.width() as f32 } else { (em.cg_step_x - 32).max(160) as f32 };
                    let ch = if tb.height() > 0 { tb.height() as f32 } else { (em.cg_step_y - 32).max(100) as f32 };
                    for i in 0..per_page {
                        let Some(&entry_idx) = entries.get(*cg_page * per_page + i) else {
                            continue;
                        };
                        let Some(entry) = vm.db.cg_mode_full.get(entry_idx) else {
                            continue;
                        };
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.cg_start_x as f32 + c as f32 * em.cg_step_x as f32;
                        let ry = em.cg_start_y as f32 + r as f32 * em.cg_step_y as f32;
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + cw && vm.mouse_y >= ry && vm.mouse_y <= ry + ch;
                        let unlocked = vm.is_cg_entry_unlocked(entry);

                        if unlocked {
                            let mut drew_thumb = false;
                            // Collect all unlocked variations for this CG so multi-expression CGs
                            // animate smoothly through expressions right inside the gallery (matches PC.).
                            let mut unlocked_vars: Vec<i32> = entry
                                .visual_nos
                                .iter()
                                .copied()
                                .filter(|v| vm.persistent.cg_flags.get(v).copied().unwrap_or(0) != 0)
                                .collect();
                            if unlocked_vars.is_empty() {
                                if let Some(&v0) = entry.visual_nos.first() {
                                    unlocked_vars.push(v0);
                                }
                            }
                            let in_x = rx + 4.0;
                            let in_y = ry + 4.0;
                            let in_w = (cw - 8.0).max(16.0);
                            let in_h = (ch - 8.0).max(16.0);
                            if !unlocked_vars.is_empty() {
                                let var_count = unlocked_vars.len();
                                let period_ms = 1800u64;
                                let fade_ms = 380u64;
                                let t_ms = (now_ms.max(0) as u64).wrapping_add((i as u64) * 260);
                                let step_idx = ((t_ms / period_ms) as usize) % var_count;
                                let phase_ms = t_ms % period_ms;
                                let cur_vno = unlocked_vars[step_idx];
                                let next_vno = unlocked_vars[(step_idx + 1) % var_count];

                                let load_cg_thumb = |this: &mut Self, vno: i32| -> Option<(crate::renderer::TexHandle, u32, u32)> {
                                    let v = vm.db.visuals.get(vno as usize)?;
                                    if !v.parts_file.is_empty() {
                                        let part_thumb = format!("{}{}", em.cg_thumb_prefix, v.parts_file);
                                        if let Some(t) = this.get_or_load_texture(&part_thumb) {
                                            return Some(t);
                                        }
                                    }
                                    let base_thumb = format!("{}{}", em.cg_thumb_prefix, v.base_file);
                                    if v.parts_file.is_empty() {
                                        if let Some(t) = this.get_or_load_texture(&base_thumb) {
                                            return Some(t);
                                        }
                                    }
                                    this.get_or_load_visual_composite(&v.base_file, &v.parts_file, v.parts_x, v.parts_y)
                                        .or_else(|| this.get_or_load_texture(&base_thumb))
                                };

                                if let Some((tex, _, _)) = load_cg_thumb(self, cur_vno) {
                                    self.batch.push_rect(tex, BlendMode::Alpha, in_x, in_y, in_w, in_h, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                                    drew_thumb = true;
                                }
                                if var_count > 1 && phase_ms >= period_ms - fade_ms {
                                    let alpha = ((phase_ms - (period_ms - fade_ms)) as f32 / fade_ms as f32).clamp(0.0, 1.0);
                                    if let Some((ntex, _, _)) = load_cg_thumb(self, next_vno) {
                                        self.batch.push_rect(ntex, BlendMode::Alpha, in_x, in_y, in_w, in_h, 0.0, 0.0, 1.0, 1.0, [1.0, 1.0, 1.0, alpha], [0.0; 4]);
                                    }
                                }
                            }
                            if !drew_thumb && em.cg_thumb_anim >= 0 {
                                self.draw_spm(&btn_spm, em.cg_thumb_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        } else if em.cg_thumb_anim >= 0 {
                            self.draw_spm(&btn_spm, em.cg_thumb_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        } else {
                            self.batch.push_solid(rx, ry, cw, ch, [0.12, 0.16, 0.24, 0.85]);
                        }
                        if em.cg_frame_anim >= 0 {
                            let ftint = if hov && unlocked { [1.22, 1.22, 1.22, 1.0] } else { [1.0; 4] };
                            self.draw_spm(&btn_spm, em.cg_frame_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, ftint, [0.0; 4], None, false, false);
                        }
                    }
                    let total_pages = (entries.len().max(1) + per_page - 1) / per_page.max(1);
                    let ratio = if total_pages > 1 { *cg_page as f32 / (total_pages - 1) as f32 } else { 0.0 };
                    self.draw_right_scroll_bar(vm, ratio, 1.0 / total_pages.max(1) as f32);
                } else if *mode == 1 {
                    let cols = em.music_cols.max(1) as usize;
                    let rows = em.music_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let mb = self.get_spm(&btn_spm).map(|m| m.get_bounds(em.music_btn_anim, -1)).unwrap_or_default();
                    let mw = if mb.width() > 0 { mb.width() as f32 } else { (em.music_step_x - 20).max(240) as f32 };
                    let mh = if mb.height() > 0 { mb.height() as f32 } else { (em.music_step_y - 12).max(46) as f32 };
                    let cur_bgm = vm.audio.lock().map(|a| a.current_bgm_no()).unwrap_or(-1);
                    let bgm_name_spm = ui.resolve_ui_spm(UiSpmKind::BgmName);
                    let play_bgm_spm = ui.resolve_ui_spm(UiSpmKind::PlayBgmName);
                    for (i, &bgm_no) in vm.db.music_mode_bgms.iter().take(per_page).enumerate() {
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.music_start_x as f32 + c as f32 * em.music_step_x as f32;
                        let ry = em.music_start_y as f32 + r as f32 * em.music_step_y as f32;
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + mw && vm.mouse_y >= ry && vm.mouse_y <= ry + mh;
                        let unlocked = vm.is_bgm_unlocked(bgm_no);
                        let is_playing = unlocked && cur_bgm == bgm_no;

                        let play_b = if is_playing {
                            self.get_spm(&play_bgm_spm).map(|m| m.get_bounds(bgm_no, -1)).unwrap_or_default()
                        } else {
                            Default::default()
                        };
                        let play_replaces_pill = is_playing
                            && play_b.width() as f32 >= mw * 0.92
                            && play_b.height() as f32 >= mh * 0.85;

                        if play_replaces_pill {
                            self.draw_spm(&play_bgm_spm, bgm_no, -1, now_ms, true, rx + mw * 0.5, ry + mh * 0.5, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        } else {
                            if em.music_btn_anim >= 0 && mb.width() > 0 {
                                let tint = if hov && unlocked { [1.14, 1.14, 1.14, 1.0] } else { [1.0; 4] };
                                self.draw_spm(&btn_spm, em.music_btn_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                            } else {
                                self.batch.push_solid(rx, ry, mw, mh, [0.09, 0.13, 0.22, 0.82]);
                            }
                            if unlocked {
                                let name_spm = if is_playing && play_b.width() > 0 {
                                    &play_bgm_spm
                                } else {
                                    &bgm_name_spm
                                };
                                let nb = self.get_spm(name_spm).map(|m| m.get_bounds(bgm_no, -1)).unwrap_or_default();
                                if nb.width() > 0 && nb.height() > 0 {
                                    self.draw_spm(name_spm, bgm_no, -1, now_ms, true, rx + mw * 0.5, ry + mh * 0.5, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                                } else {
                                    let title = vm
                                        .db
                                        .bgms
                                        .get(bgm_no as usize)
                                        .map(|b| if b.title.is_empty() { b.file_base_name.clone() } else { b.title.clone() })
                                        .unwrap_or_else(|| format!("BGM #{bgm_no}"));
                                    let tw = font.measure_text(&title, 24.0, 0.8);
                                    let col = if is_playing { [0.0, 0.92, 1.0, 1.0] } else { [1.0; 4] };
                                    self.draw_text_styled(font, &title, rx + (mw - tw) * 0.5, ry + (mh - 24.0) * 0.48, 24.0, 0.8, col, Some([0.0, 0.0, 0.0, 0.85]), 2, 0, 1, 0);
                                }
                            }
                        }
                    }
                    self.draw_right_scroll_bar(vm, 0.0, (per_page as f32 / vm.db.music_mode_bgms.len().max(per_page) as f32).clamp(0.2, 1.0));
                } else if *mode == 2 {
                    // Replay Mode grid (CG replay entries).
                    for (ti, anim, rx, ry, rw, rh) in vm.extra_mode_replay_tab_rects(self) {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let spm_use = if *char_tab == ti || hov { &tab_sel_spm } else { &tab_spm };
                        let bb = self.get_spm(spm_use).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                        if bb.width() >= 24 && bb.height() >= 24 {
                            self.draw_spm(spm_use, anim, -1, now_ms, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                    let cols = em.replay_cols.max(1) as usize;
                    let rows = em.replay_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let entries = vm.extra_mode_replay_entries_for_tab(*char_tab);
                    let tb = self.get_spm(&btn_spm).map(|m| m.get_bounds(em.replay_thumb_anim, -1)).unwrap_or_default();
                    let cw = if tb.width() > 0 { tb.width() as f32 } else { (em.replay_step_x - 24).max(160) as f32 };
                    let ch = if tb.height() > 0 { tb.height() as f32 } else { (em.replay_step_y - 24).max(100) as f32 };
                    for i in 0..per_page {
                        let Some(&entry_idx) = entries.get(*cg_page * per_page + i) else {
                            continue;
                        };
                        let Some(entry) = vm.db.replay_mode_entries.get(entry_idx) else {
                            continue;
                        };
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.replay_start_x as f32 + c as f32 * em.replay_step_x as f32;
                        let ry = em.replay_start_y as f32 + r as f32 * em.replay_step_y as f32;
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + cw && vm.mouse_y >= ry && vm.mouse_y <= ry + ch;
                        let unlocked = vm.is_replay_entry_unlocked(entry);
                        if em.replay_thumb_anim >= 0 {
                            let tint = if hov && unlocked { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] };
                            self.draw_spm(&btn_spm, em.replay_thumb_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                        }
                        if em.replay_frame_anim >= 0 {
                            self.draw_spm(&btn_spm, em.replay_frame_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                    let total_pages = (entries.len().max(1) + per_page - 1) / per_page.max(1);
                    let ratio = if total_pages > 1 { *cg_page as f32 / (total_pages - 1) as f32 } else { 0.0 };
                    self.draw_right_scroll_bar(vm, ratio, 1.0 / total_pages.max(1) as f32);
                } else if *mode == 4 {
                    // ExtraMode CONSTAGRAM 3x3 thumbnail grid.
                    let (heroines, feed_r, story_r) = vm.extra_consta_sidebar_rects(self);
                    for (ti, rx, ry, rw, rh) in heroines {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let spm_use = if *char_tab == ti || hov { &tab_sel_spm } else { &tab_spm };
                        let bb = self.get_spm(spm_use).map(|m| m.get_bounds(ti as i32, -1)).unwrap_or_default();
                        if bb.width() >= 24 {
                            self.draw_spm(spm_use, ti as i32, -1, now_ms, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                    // Feed (anim 19) & Story (anim 20) filter buttons right-aligned below the 3 heroines
                    let hov_feed = vm.mouse_x >= feed_r.0 && vm.mouse_x <= feed_r.0 + feed_r.2 && vm.mouse_y >= feed_r.1 && vm.mouse_y <= feed_r.1 + feed_r.3;
                    let hov_story = vm.mouse_x >= story_r.0 && vm.mouse_x <= story_r.0 + story_r.2 && vm.mouse_y >= story_r.1 && vm.mouse_y <= story_r.1 + story_r.3;
                    let feed_spm = if !*consta_story || hov_feed { &tab_sel_spm } else { &tab_spm };
                    let story_spm = if *consta_story || hov_story { &tab_sel_spm } else { &tab_spm };
                    self.draw_spm(feed_spm, 19, -1, now_ms, true, 0.0, feed_r.1, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    self.draw_spm(story_spm, 20, -1, now_ms, true, 0.0, story_r.1, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                    // 3x3 Constagram thumbnail grid at exact CG grid coordinates (400x218 tiles + CGThumbnailFrame.)
                    let cols = em.cg_cols.max(1) as usize;
                    let rows = em.cg_rows.max(1) as usize;
                    let per_page = cols * rows;
                    let entries = vm.extra_consta_entries(*char_tab, *consta_story);
                    let tb = self.get_spm(&btn_spm).map(|m| m.get_bounds(em.cg_thumb_anim, -1)).unwrap_or_default();
                    let cw = if tb.width() > 0 { tb.width() as f32 } else { (em.cg_step_x - 32).max(160) as f32 };
                    let ch = if tb.height() > 0 { tb.height() as f32 } else { (em.cg_step_y - 32).max(100) as f32 };
                    for i in 0..per_page {
                        let c = i % cols;
                        let r = i / cols;
                        let rx = em.cg_start_x as f32 + c as f32 * em.cg_step_x as f32;
                        let ry = em.cg_start_y as f32 + r as f32 * em.cg_step_y as f32;
                        let Some(post) = entries.get(*cg_page * per_page + i) else {
                            continue;
                        };
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + cw && vm.mouse_y >= ry && vm.mouse_y <= ry + ch;
                        let unlocked = vm.is_consta_post_unlocked(&post.post_id);
                        if unlocked {
                            let low_id = post.post_id.to_ascii_lowercase();
                            let post_spm = if post.is_story {
                                format!("consta_storys_{:02}.spm", (post.char_id + 1).clamp(1, 3))
                            } else if low_id.starts_with("cfa") {
                                "consta_feed_cfa.spm".to_owned()
                            } else if low_id.starts_with("cfb") {
                                "consta_feed_cfb.spm".to_owned()
                            } else if low_id.starts_with("cfc") {
                                "consta_feed_cfc.spm".to_owned()
                            } else {
                                format!("consta_storys_{:02}.spm", (post.char_id + 1).clamp(1, 3))
                            };
                            let pb = self.get_spm(&post_spm).map(|m| m.get_bounds(post.anim_idx, -1)).unwrap_or_default();
                            let mut drew_crop = false;
                            if let Some(model) = self.get_spm(&post_spm) {
                                let pats = model.resolve_patterns_at_time(post.anim_idx, -1, 0, true);
                                if let Some(pat) = pats.first() {
                                    if pb.width() > 0 && pb.height() > 0 {
                                        let in_x = rx + 4.0;
                                        let in_y = ry + 4.0;
                                        let in_w = (cw - 8.0).max(16.0);
                                        let in_h = (ch - 8.0).max(16.0);
                                        // Smooth vertical scroll animation across the full 618x618 photo inside the 400x218 frame (matches PC.)
                                        let psc = (in_w / pb.width() as f32).max(in_h / pb.height() as f32);
                                        let dw = pb.width() as f32 * psc;
                                        let dh = pb.height() as f32 * psc;
                                        let ox = in_x + (in_w - dw) * 0.5 - pb.left as f32 * psc;
                                        let excess_h = (dh - in_h).max(0.0);
                                        let pan_t = 0.5 - 0.5 * ((now_ms as f32 * 0.00085 + i as f32 * 0.55).cos());
                                        let oy = in_y - excess_h * pan_t - pb.top as f32 * psc;
                                        for ly in &pat.layers {
                                            if ly.img_idx < 0 || (ly.img_idx as usize) >= model.images.len() {
                                                continue;
                                            }
                                            let img_name = &model.images[ly.img_idx as usize];
                                            let Some((tex, tw, th)) = self.get_or_load_texture(img_name) else {
                                                continue;
                                            };
                                            if tw == 0 || th == 0 { continue; }
                                            let qx0 = ox + ly.dst_left as f32 * psc;
                                            let qy0 = oy + ly.dst_top as f32 * psc;
                                            let qx1 = ox + ly.dst_right as f32 * psc;
                                            let qy1 = oy + ly.dst_bottom as f32 * psc;
                                            let cx0 = qx0.max(in_x);
                                            let cy0 = qy0.max(in_y);
                                            let cx1 = qx1.min(in_x + in_w);
                                            let cy1 = qy1.min(in_y + in_h);
                                            if cx1 <= cx0 || cy1 <= cy0 { continue; }
                                            let su0 = ly.src_left as f32 / tw as f32;
                                            let sv0 = ly.src_top as f32 / th as f32;
                                            let su1 = ly.src_right as f32 / tw as f32;
                                            let sv1 = ly.src_bottom as f32 / th as f32;
                                            let fw = (qx1 - qx0).max(0.001);
                                            let fh = (qy1 - qy0).max(0.001);
                                            let u0 = su0 + (su1 - su0) * ((cx0 - qx0) / fw);
                                            let u1 = su0 + (su1 - su0) * ((cx1 - qx0) / fw);
                                            let v0 = sv0 + (sv1 - sv0) * ((cy0 - qy0) / fh);
                                            let v1 = sv0 + (sv1 - sv0) * ((cy1 - qy0) / fh);
                                            self.batch.push_rect(tex, BlendMode::Alpha, cx0, cy0, cx1 - cx0, cy1 - cy0, u0, v0, u1, v1, [1.0; 4], [0.0; 4]);
                                            drew_crop = true;
                                        }
                                    }
                                }
                            }
                            if !drew_crop && em.cg_thumb_anim >= 0 {
                                self.draw_spm(&btn_spm, em.cg_thumb_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        } else if em.cg_thumb_anim >= 0 {
                            self.draw_spm(&btn_spm, em.cg_thumb_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        } else {
                            self.batch.push_solid(rx, ry, cw, ch, [0.12, 0.72, 0.86, 0.90]);
                        }
                        if em.cg_frame_anim >= 0 {
                            let ftint = if hov && unlocked { [1.22, 1.22, 1.22, 1.0] } else { [1.0; 4] };
                            self.draw_spm(&btn_spm, em.cg_frame_anim, -1, now_ms, true, rx, ry, 1.0, 1.0, 0.0, 0.0, 0.0, ftint, [0.0; 4], None, false, false);
                        }
                    }
                    let total_pages = (entries.len().max(1) + per_page - 1) / per_page.max(1);
                    let ratio = if total_pages > 1 { *cg_page as f32 / (total_pages - 1) as f32 } else { 0.0 };
                    self.draw_right_scroll_bar(vm, ratio, 1.0 / total_pages.max(1) as f32);
                }

                // ExtraModeControlBar (`BACK` on Seifuku; `[X]` + `[Exit]` on Ai Kiss) + `SoundBar.spm`!
                let ctrl_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeControlBar);
                for &(_, rx, ry, rw, rh, anim, _) in &vm.extra_mode_ctrl_rects(self) {
                    let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                    let tint = if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] };
                    let bb = self.get_spm(&ctrl_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                    self.draw_spm(&ctrl_spm, anim, -1, now_ms, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                }
                self.draw_extra_sound_bar(vm, font);
            }
            OverlayState::ConstagramMenu { post_idx, story_mode, from_extra } => {
                // Background from constamodebg.dat (visual[1527]) or live game scene with subtle backdrop.
                let mut drew_bg = false;
                if *from_extra && vm.db.consta_mode_bg_vis >= 0 {
                    if let Some(v) = vm.db.visuals.get(vm.db.consta_mode_bg_vis as usize) {
                        if let Some((tex, _, _)) = self.get_or_load_texture(&v.base_file) {
                            self.batch.push_rect(tex, BlendMode::Alpha, 0.0, 0.0, sw, sh, 0.0, 0.0, 1.0, 1.0, [1.0; 4], [0.0; 4]);
                            drew_bg = true;
                        }
                    }
                }
                if !drew_bg {
                    self.batch.push_solid(0.0, 0.0, sw, sh, [0.02, 0.05, 0.10, 0.42]);
                }

                let c_spm = ui.resolve_ui_spm(UiSpmKind::ConstagramMenu);
                let base_anim = if *from_extra { 1 } else { 0 };
                let base_pat = if *story_mode { 1 } else { 0 };
                let (sc, base_x, base_y) = if *from_extra {
                    (0.84f32, 540.0f32, 96.0f32)
                } else {
                    (1.0f32, (sw - 1109.0) * 0.5, 0.0f32)
                };
                let ml_x = (vm.mouse_x - base_x) / sc;
                let ml_y = (vm.mouse_y - base_y) / sc;

                // When opened from ExtraMode, render ExtraMode top bar, Feed/Story tabs, archive label, BACK, and SoundBar.
                if *from_extra {
                    let title_spm = ui.resolve_ui_spm(UiSpmKind::TitleBar);
                    let tb_a = ui.title_bar_anims[7];
                    if tb_a >= 0 {
                        let b = self.get_spm(&title_spm).map(|m| m.get_bounds(tb_a, -1)).unwrap_or_default();
                        if b.width() > 0 {
                            self.draw_spm(&title_spm, tb_a, -1, 0, true, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                    let ex_bar_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeBar);
                    for &(t_idx, rx, ry, rw, rh, anim_on, anim_off, _) in &vm.extra_mode_tab_rects(self) {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let anim = if t_idx == 4 || hov {
                            if anim_on >= 0 { anim_on } else { anim_off }
                        } else if anim_off >= 0 {
                            anim_off
                        } else {
                            anim_on
                        };
                        if anim >= 0 {
                            let bb = self.get_spm(&ex_bar_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                            self.draw_spm(&ex_bar_spm, anim, -1, 0, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                    }
                    let tab_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeTabButton);
                    let tab_sel_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeTabSelectButton);
                    let em = &ui.extra_mode;
                    let base_ty = (em.cg_tab_frame_y + em.cg_tab_btn_rel_y) as f32;
                    let step_h = em.cg_tab_btn_h.max(140) as f32;
                    for (ti, anim_i) in [(0usize, 19i32), (1usize, 20i32)] {
                        let ty = base_ty + ti as f32 * step_h;
                        let active = (*story_mode && ti == 1) || (!*story_mode && ti == 0);
                        let hov = vm.mouse_x >= 40.0 && vm.mouse_x <= 470.0 && vm.mouse_y >= ty && vm.mouse_y <= ty + 140.0;
                        let spm_use = if active || hov { &tab_sel_spm } else { &tab_spm };
                        self.draw_spm(spm_use, anim_i, -1, 0, true, 0.0, ty, 1.0, 1.0, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    }
                    // Archive badge graphic (`text_archive.png`, anim 13) on left below tabs
                    self.draw_spm(&c_spm, 13, 0, 0, true, 48.0, base_ty + step_h * 2.0 + 36.0, 0.9, 0.9, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                }

                // Phone frame (`Consta_Feed.png` f0 or `Consta_Story.png` f1)
                self.draw_spm(&c_spm, base_anim, base_pat, 0, true, base_x, base_y, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                // Back button INSIDE top-right phone header ONLY in gameplay Constagram (Extra Archive uses bottom-left BACK.)
                if !*from_extra {
                    let back_anim = if *story_mode { 4 } else { 3 };
                    let hov_back = ml_x >= 884.0 && ml_x <= 976.0 && ml_y >= 130.0 && ml_y <= 220.0;
                    self.draw_spm(&c_spm, back_anim, if hov_back { 1 } else { 0 }, 0, true, base_x + 892.0 * sc, base_y + 138.0 * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                }

                let posts = if *story_mode {
                    vm.consta_story_posts(*from_extra, vm.consta_story_char_idx)
                } else {
                    vm.consta_feed_posts(*from_extra)
                };

                if *story_mode {
                    // Story mode (`Consta_Story.png` dark UI without Feed Up/Down arrows).
                    if let Some(post) = posts.get(*post_idx) {
                        // White heroine username graphic (`anim[10]` f1=Yui, f2=Himari, f3=Mio) in dark Story header.
                        let name_pat = (post.char_id + 1).clamp(1, 3);
                        self.draw_spm(&c_spm, 10, name_pat, 0, true, base_x + 335.0 * sc, base_y + 162.0 * sc, 0.92 * sc, 0.92 * sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                        let story_spm = format!("consta_storys_{:02}.spm", (post.char_id + 1).clamp(1, 3));
                        let pb = self.get_spm(&story_spm).map(|m| m.get_bounds(post.anim_idx, -1)).unwrap_or_default();
                        let px_box = base_x + 178.0 * sc;
                        let py_box = base_y + 270.0 * sc;
                        let box_dim = 750.0 * sc;
                        if pb.width() > 0 && pb.height() > 0 {
                            let psc = (box_dim / pb.width() as f32).min(box_dim / pb.height() as f32);
                            let dx = px_box + (box_dim - pb.width() as f32 * psc) * 0.5 - pb.left as f32 * psc;
                            let dy = py_box + (box_dim - pb.height() as f32 * psc) * 0.5 - pb.top as f32 * psc;
                            self.draw_spm(&story_spm, post.anim_idx, -1, 0, true, dx, dy, psc, psc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }
                        // Top time gauge bar (`anim[11]` base + `anim[12]` fill)
                        self.draw_spm(&c_spm, 11, 0, 0, true, base_x + 244.0 * sc, base_y + 294.0 * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        let prog = ((*post_idx + 1) as f32 / posts.len().max(1) as f32).clamp(0.1, 1.0);
                        self.draw_spm(&c_spm, 12, 0, 0, true, base_x + 244.0 * sc, base_y + 294.0 * sc, prog * sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                        // 3-Frame Like Heart (`anim[02]` f0=gray, f1=pink, f2=hover) at bottom-right of Story photo.
                        let hx_l = 178.0 + 750.0 - 65.0;
                        let hy_l = 270.0 + 750.0 - 60.0;
                        let liked = vm.persistent.consta_liked_posts.contains(&post.post_id);
                        let hov_heart = ml_x >= hx_l - 60.0 && ml_x <= hx_l + 60.0 && ml_y >= hy_l - 54.0 && ml_y <= hy_l + 54.0;
                        let heart_pat = if liked { 1 } else if hov_heart { 2 } else { 0 };
                        self.draw_spm(&c_spm, 2, heart_pat, 0, true, base_x + hx_l * sc, base_y + hy_l * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    } else {
                        self.draw_text(font, "No Stories yet.", base_x + 420.0 * sc, base_y + 520.0 * sc, 28.0 * sc, 0.5, [0.85, 0.88, 0.94, 1.0], None, false);
                    }
                } else {
                    // Feed mode (`Consta_Feed.png` light UI).
                    // Up (anim 6) & Down (anim 5) 3-frame scroll buttons in right column of phone screen
                    let can_up = !posts.is_empty() && *post_idx > 0;
                    let can_down = !posts.is_empty() && *post_idx + 1 < posts.len();
                    let hov_up = ml_x >= 884.0 && ml_x <= 976.0 && ml_y >= 286.0 && ml_y <= 380.0;
                    let hov_down = ml_x >= 884.0 && ml_x <= 976.0 && ml_y >= 924.0 && ml_y <= 1018.0;
                    let up_pat = if !can_up { 1 } else if hov_up { 2 } else { 0 };
                    let down_pat = if !can_down { 1 } else if hov_down { 2 } else { 0 };
                    self.draw_spm(&c_spm, 6, up_pat, 0, true, base_x + 892.0 * sc, base_y + 294.0 * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                    self.draw_spm(&c_spm, 5, down_pat, 0, true, base_x + 892.0 * sc, base_y + 932.0 * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                    // Story avatars in header row left of Back button (`x = 746, 630, 514`, `y = 120`).
                    if !*from_extra {
                        let story_chars = vm.consta_available_story_chars(false);
                        for (i, &(cid, has_unread)) in story_chars.iter().enumerate() {
                            let ax = 746.0 - i as f32 * 116.0;
                            let ay = 120.0f32;
                            let icon_anim = if has_unread { 7 } else { 8 };
                            let char_pat = (cid + 1).clamp(1, 3);
                            self.draw_spm(&c_spm, icon_anim, char_pat, 0, true, base_x + ax * sc, base_y + ay * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            let hov_av = ml_x >= ax && ml_x <= ax + 110.0 && ml_y >= ay && ml_y <= ay + 112.0;
                            if hov_av {
                                self.draw_spm(&c_spm, 9, 0, 0, true, base_x + ax * sc, base_y + ay * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                            }
                        }
                    }

                    if let Some(post) = posts.get(*post_idx) {
                        // 618x618 feed photo at phone-local (246, 266).
                        let photo_x_l = 246.0f32;
                        let photo_y_l = 266.0f32;
                        let photo_size_l = 618.0f32;

                        let low_id = post.post_id.to_ascii_lowercase();
                        let feed_spm = if low_id.starts_with("cfa") {
                            "consta_feed_cfa.spm".to_owned()
                        } else if low_id.starts_with("cfb") {
                            "consta_feed_cfb.spm".to_owned()
                        } else if low_id.starts_with("cfc") {
                            "consta_feed_cfc.spm".to_owned()
                        } else {
                            format!("consta_storys_{:02}.spm", (post.char_id + 1).clamp(1, 3))
                        };
                        let pb = self.get_spm(&feed_spm).map(|m| m.get_bounds(post.anim_idx, -1)).unwrap_or_default();
                        if pb.width() > 0 && pb.height() > 0 {
                            let psc = ((photo_size_l * sc) / pb.width() as f32).min((photo_size_l * sc) / pb.height() as f32);
                            let dx = base_x + photo_x_l * sc - pb.left as f32 * psc;
                            let dy = base_y + photo_y_l * sc - pb.top as f32 * psc;
                            self.draw_spm(&feed_spm, post.anim_idx, -1, 0, true, dx, dy, psc, psc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);
                        }

                        // Poster circular icon (`anim[08]`, `1=Yui, 2=Himari, 3=Mio`) overlaid on top-left corner of photo.
                        let char_pat = (post.char_id + 1).clamp(1, 3);
                        self.draw_spm(&c_spm, 8, char_pat, 0, true, base_x + (photo_x_l + 8.0) * sc, base_y + (photo_y_l + 8.0) * sc, 0.92 * sc, 0.92 * sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                        // 3-Frame Like Heart (`anim[02]` f0=gray, f1=pink, f2=cyan-hover) docked over bottom-right corner of photo.
                        let hx_l = photo_x_l + photo_size_l - 60.0;
                        let hy_l = photo_y_l + photo_size_l - 54.0;
                        let liked = vm.persistent.consta_liked_posts.contains(&post.post_id);
                        let hov_heart = ml_x >= hx_l - 60.0 && ml_x <= hx_l + 60.0 && ml_y >= hy_l - 54.0 && ml_y <= hy_l + 54.0;
                        let heart_pat = if liked { 1 } else if hov_heart { 2 } else { 0 };
                        self.draw_spm(&c_spm, 2, heart_pat, 0, true, base_x + hx_l * sc, base_y + hy_l * sc, sc, sc, 0.0, 0.0, 0.0, [1.0; 4], [0.0; 4], None, false, false);

                        // Crisp 30px caption directly below photo (`(246, 906)`), word-wrapped to 618px.
                        let cap_px = 30.0 * sc;
                        let cap_max_w = photo_size_l * sc;
                        let cap_y0 = base_y + (photo_y_l + photo_size_l + 22.0) * sc;
                        let cap = post.caption.replace("@n", "\n");
                        let mut cap_lines: Vec<String> = Vec::new();
                        for raw_l in cap.lines() {
                            if cap_lines.len() >= 4 { break; }
                            let mut cur = String::new();
                            let mut cw = 0.0f32;
                            for ch in raw_l.chars() {
                                let w = font.measure_char(ch, cap_px) + 0.5;
                                if !cur.is_empty() && cw + w > cap_max_w {
                                    cap_lines.push(std::mem::take(&mut cur));
                                    cw = 0.0;
                                    if cap_lines.len() >= 4 { break; }
                                    if ch == ' ' { continue; }
                                }
                                cur.push(ch);
                                cw += w;
                            }
                            if !cur.is_empty() && cap_lines.len() < 4 {
                                cap_lines.push(cur);
                            }
                        }
                        for (li, line) in cap_lines.iter().enumerate() {
                            self.draw_text(
                                font,
                                line,
                                base_x + photo_x_l * sc,
                                cap_y0 + li as f32 * 38.0 * sc,
                                cap_px,
                                0.5,
                                [0.14, 0.17, 0.22, 1.0],
                                None,
                                false,
                            );
                        }
                    } else {
                        self.draw_text(font, "No Constagram posts yet.", base_x + 360.0 * sc, base_y + 480.0 * sc, 28.0 * sc, 0.5, [0.35, 0.40, 0.48, 1.0], None, false);
                    }
                }

                // When opened from ExtraMode, also draw bottom-left BACK + bottom-right SoundBar.
                if *from_extra {
                    let ctrl_spm = ui.resolve_ui_spm(UiSpmKind::ExtraModeControlBar);
                    for &(_, rx, ry, rw, rh, anim, _) in &vm.extra_mode_ctrl_rects(self) {
                        let hov = vm.mouse_x >= rx && vm.mouse_x <= rx + rw && vm.mouse_y >= ry && vm.mouse_y <= ry + rh;
                        let tint = if hov { [1.18, 1.18, 1.18, 1.0] } else { [1.0; 4] };
                        let bb = self.get_spm(&ctrl_spm).map(|m| m.get_bounds(anim, -1)).unwrap_or_default();
                        self.draw_spm(&ctrl_spm, anim, -1, 0, true, rx - bb.left as f32, ry - bb.top as f32, 1.0, 1.0, 0.0, 0.0, 0.0, tint, [0.0; 4], None, false, false);
                    }
                    self.draw_extra_sound_bar(vm, font);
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

                // Top status strip (LOVE / FOLLOW)
                self.draw_produce_hud(vm, font);

                // Title header pill
                let title = vm
                    .db
                    .produce_infos
                    .get(*produce_id)
                    .map(|p| p.title.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("いちゃらぶタイム");
                self.batch.push_solid(
                    24.0 * scale,
                    64.0 * scale,
                    380.0 * scale,
                    88.0 * scale,
                    [0.92, 0.38, 0.58, 0.90],
                );
                let step_lbl = if *picking_touch { "タッチ選択中" } else { "アイテム選択中" };
                self.draw_text_styled(
                    font,
                    title,
                    44.0 * scale,
                    74.0 * scale,
                    22.0 * scale,
                    0.5,
                    [1.0; 4],
                    Some([0.35, 0.08, 0.18, 0.9]),
                    1,
                    0,
                    1,
                    0,
                );
                self.draw_text_styled(
                    font,
                    step_lbl,
                    44.0 * scale,
                    108.0 * scale,
                    30.0 * scale,
                    0.5,
                    [1.0; 4],
                    Some([0.35, 0.08, 0.18, 0.9]),
                    2,
                    0,
                    1,
                    0,
                );

                // 3 choice cards from ProduceSelectItem / ProduceTouchItem
                let active_choices = if *picking_touch {
                    vm.db.produce_touch_items.get(*produce_id)
                } else {
                    vm.db.produce_select_items.get(*produce_id)
                };
                let cur_sel = if *picking_touch { *selected_touch } else { *selected_item };
                if let Some(arr) = active_choices {
                    for (ci, ch) in arr.iter().enumerate() {
                        if ch.label.is_empty() && ch.item_idx <= 0 {
                            continue;
                        }
                        let cx = px_x + ci as f32 * (card_w + gap);
                        let cy = px_y;
                        let is_sel = ci == cur_sel;
                        let hov = vm.mouse_x >= cx
                            && vm.mouse_x <= cx + card_w
                            && vm.mouse_y >= cy
                            && vm.mouse_y <= cy + card_h;
                        let bg = if is_sel {
                            [0.98, 0.48, 0.66, 0.95]
                        } else if hov {
                            [0.92, 0.95, 1.0, 0.92]
                        } else {
                            [0.88, 0.90, 0.94, 0.88]
                        };
                        self.batch.push_solid(cx, cy, card_w, card_h, bg);
                        self.batch.push_solid(
                            cx + 8.0 * scale,
                            cy + 8.0 * scale,
                            card_w - 16.0 * scale,
                            card_h - 68.0 * scale,
                            [1.0, 1.0, 1.0, 0.94],
                        );
                        if !ch.image_id.is_empty() {
                            if let Some((tex, tw, th)) = self.get_or_load_texture(&ch.image_id) {
                                let max_iw = card_w - 28.0 * scale;
                                let max_ih = card_h - 80.0 * scale;
                                let isc = (max_iw / tw.max(1) as f32).min(max_ih / th.max(1) as f32);
                                let dw = tw as f32 * isc;
                                let dh = th as f32 * isc;
                                self.batch.push_rect(
                                    tex,
                                    BlendMode::Alpha,
                                    cx + (card_w - dw) * 0.5,
                                    cy + 14.0 * scale + (max_ih - dh) * 0.5,
                                    dw,
                                    dh,
                                    0.0,
                                    0.0,
                                    1.0,
                                    1.0,
                                    [1.0; 4],
                                    [0.0; 4],
                                );
                            }
                        }
                        let lbl_px = 24.0 * scale;
                        let lw = font.measure_text(&ch.label, lbl_px, 0.5);
                        self.draw_text_styled(
                            font,
                            &ch.label,
                            cx + (card_w - lw).max(8.0) * 0.5,
                            cy + card_h - 46.0 * scale,
                            lbl_px,
                            0.5,
                            if is_sel { [1.0; 4] } else { [0.16, 0.18, 0.24, 1.0] },
                            if is_sel { Some([0.4, 0.08, 0.2, 0.9]) } else { None },
                            if is_sel { 1 } else { 0 },
                            0,
                            1,
                            0,
                        );
                    }
                }

                // Confirm button (`決定`) at bottom-right matching `ityalovetime.jpg`
                let ok_x = px_x + 2.0 * (card_w + gap);
                let ok_y = px_y + card_h + 44.0 * scale;
                let ok_w = card_w;
                let ok_h = 110.0 * scale;
                let hov_ok = vm.mouse_x >= ok_x
                    && vm.mouse_x <= ok_x + ok_w
                    && vm.mouse_y >= ok_y
                    && vm.mouse_y <= ok_y + ok_h;
                self.batch.push_solid(
                    ok_x,
                    ok_y,
                    ok_w,
                    ok_h,
                    if hov_ok { [0.98, 0.80, 0.22, 0.96] } else { [0.62, 0.65, 0.70, 0.94] },
                );
                let ok_lbl = "決定";
                let ok_px = 38.0 * scale;
                let ow = font.measure_text(ok_lbl, ok_px, 1.0);
                self.draw_text_styled(
                    font,
                    ok_lbl,
                    ok_x + (ok_w - ow) * 0.5,
                    ok_y + (ok_h - ok_px) * 0.5,
                    ok_px,
                    1.0,
                    [1.0; 4],
                    Some([0.1, 0.1, 0.14, 0.95]),
                    2,
                    0,
                    1,
                    0,
                );
            }
            OverlayState::None => {}
        }
    }

    pub(crate) fn draw_native_cursor(&mut self, vm: &NexasVm) {
        let ui = &vm.db.ui;
        let spm = ui.resolve_ui_spm(UiSpmKind::MouseCursor);
        let anim = if vm.fix_cursor_type >= 0 {
            vm.fix_cursor_type
        } else {
            ui.mouse_cursor_anim_no
        };
        if anim >= 0 {
            self.draw_spm(
                &spm,
                anim,
                -1,
                vm.clock_ms as i64,
                true,
                vm.mouse_x,
                vm.mouse_y,
                1.0,
                1.0,
                0.0,
                0.0,
                0.0,
                [1.0; 4],
                [0.0; 4],
                None,
                false,
                false,
            );
        } else {
            // Crisp fallback pointer if a game has no cursor SPM
            self.batch.push_solid(vm.mouse_x - 2.0, vm.mouse_y - 2.0, 14.0, 14.0, [1.0, 1.0, 1.0, 0.95]);
        }
    }
}
