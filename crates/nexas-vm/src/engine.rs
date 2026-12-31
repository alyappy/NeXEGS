use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nexas_assets::{GameDatabase, NexasVfs, TextEncoding};

use crate::audio::AudioMixer;
use crate::font::FontSystem;
use crate::renderer::{RenderBackend, WgpuRenderer};
use crate::save::SaveManager;
use crate::scene::{CheckWindowAction, OverlayState, PendingTextEdit};
use crate::vm::NexasVm;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineAction {
    OpenSystemMenu,
    OpenSaveMenu,
    OpenLoadMenu,
    OpenBackLog,
    OpenConfigMenu,
    ToggleAuto,
    ToggleSkip,
    ToggleHideWindow,
    ToggleCursorMode,
    QuickSave,
    QuickLoad,
    ReturnTitle,
    Cancel,
    Advance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKey {
    Enter,
    Space,
    Escape,
    Control,
    PageUp,
    PageDown,
    Up,
    Down,
    F1,
    F2,
    F5,
    F9,
}

pub struct NexasEngine {
    pub vm: NexasVm,
    pub font: FontSystem,
    pub renderer: WgpuRenderer,
    pub audio: Arc<Mutex<AudioMixer>>,
}

impl NexasEngine {
    pub fn open<P: AsRef<Path>>(
        game_dir: P,
        save_dir: Option<PathBuf>,
        encoding: TextEncoding,
        preferred_script_pack: Option<&str>,
        initial_surface: Option<(wgpu::Instance, wgpu::Surface<'static>, u32, u32)>,
    ) -> Result<Self, String> {
        Self::open_with_backend(
            game_dir,
            save_dir,
            encoding,
            preferred_script_pack,
            RenderBackend::Auto,
            initial_surface,
        )
    }

    pub fn open_with_backend<P: AsRef<Path>>(
        game_dir: P,
        save_dir: Option<PathBuf>,
        encoding: TextEncoding,
        preferred_script_pack: Option<&str>,
        render_backend: RenderBackend,
        initial_surface: Option<(wgpu::Instance, wgpu::Surface<'static>, u32, u32)>,
    ) -> Result<Self, String> {
        let vfs = Arc::new(
            NexasVfs::open(&game_dir, encoding, preferred_script_pack)
                .map_err(|e| format!("Failed to open VFS: {e}"))?,
        );
        if !vfs.exists("system.dat") && !vfs.exists("system.datu8") {
            return Err(format!(
                "No NeXAS system.dat / system.datu8 found in {}",
                game_dir.as_ref().display()
            ));
        }

        let db = Arc::new(GameDatabase::load_all(&vfs));
        let final_save_dir = save_dir.unwrap_or_else(|| {
            // Check <GameDir>/Save (case-insensitively on Unix/Android) first
            let local_save = game_dir.as_ref().join("Save");
            if local_save.join("Config.dat").is_file() {
                return local_save;
            }
            if let Ok(rd) = std::fs::read_dir(game_dir.as_ref()) {
                for entry in rd.flatten() {
                    if entry.path().is_dir() {
                        if let Some(n) = entry.file_name().to_str() {
                            if n.eq_ignore_ascii_case("save") {
                                return entry.path();
                            }
                        }
                    }
                }
            }
            // On Windows desktop, fall back to the native PC Documents\<save_folder_name>\Save
            // directory (parsed directly from system.dat col 12) when it already exists.
            #[cfg(windows)]
            if !db.ui.save_folder_name.is_empty() {
                if let Ok(profile) = std::env::var("USERPROFILE") {
                    let docs_save = PathBuf::from(profile)
                        .join("Documents")
                        .join(&db.ui.save_folder_name)
                        .join("Save");
                    if docs_save.is_dir() {
                        return docs_save;
                    }
                }
            }
            local_save
        });
        let saves = SaveManager::new_with_game(final_save_dir, Arc::clone(&vfs), Arc::clone(&db));
        let audio = Arc::new(Mutex::new(AudioMixer::default()));
        let font = FontSystem::load(&vfs, &db);
        let renderer = WgpuRenderer::new_with_backend(
            Arc::clone(&vfs),
            db.screen_width.max(1) as u32,
            db.screen_height.max(1) as u32,
            render_backend,
            initial_surface,
        )?;
        let mut vm = NexasVm::new(vfs, db, Arc::clone(&audio), saves);

        if !vm.boot() {
            return Err("Failed to boot initial NeXAS script".into());
        }

        Ok(Self {
            vm,
            font,
            renderer,
            audio,
        })
    }

    pub fn title(&self) -> &str {
        &self.vm.db.game_title
    }

    pub fn virtual_size(&self) -> (u32, u32) {
        (self.renderer.virtual_w, self.renderer.virtual_h)
    }

    pub fn step(&mut self, dt_ms: f32) {
        self.vm.step(dt_ms, &mut self.renderer);

        // Fulfill any pending save request with a real GPU-rendered thumbnail.
        if let Some(slot) = self.vm.pending_save_slot.take() {
            self.renderer.render_frame(&mut self.vm, &mut self.font, false);
            let rgba = self.renderer.readback_final_rgba();
            let (w, h) = self.virtual_size();
            let data = self.vm.create_save_data(slot);
            self.vm.saves.save_slot(&data, Some((&rgba, w, h)));
            self.renderer.invalidate_save_thumb(slot);
            self.vm.persistent.last_saved_slot = Some(slot);
            self.vm.saves.save_global(&self.vm.persistent);
            let msg = if slot >= 144 {
                "クイックセーブしました".to_owned()
            } else if slot >= 120 {
                format!("オートセーブ{}にセーブしました", slot - 119)
            } else {
                format!("No.{}にセーブしました", slot + 1)
            };
            self.vm.show_info_message(msg, crate::scene::InfoMsgKind::Normal);
        }
    }

    pub fn render(&mut self) {
        self.renderer.render_frame(&mut self.vm, &mut self.font, true);
    }

    pub fn render_offscreen_rgba(&mut self) -> Vec<u8> {
        self.renderer.render_frame(&mut self.vm, &mut self.font, false);
        self.renderer.readback_final_rgba()
    }

    pub fn save_screenshot_png<P: AsRef<Path>>(&mut self, path: P) -> Result<(), String> {
        let rgba = self.render_offscreen_rgba();
        let (w, h) = self.virtual_size();
        let img = image::RgbaImage::from_raw(w, h, rgba)
            .ok_or_else(|| "Failed to build RgbaImage from readback".to_owned())?;
        img.save(path).map_err(|e| format!("Failed to save PNG: {e}"))
    }

    pub fn attach_surface(&mut self, surface: wgpu::Surface<'static>, w: u32, h: u32) {
        self.renderer.attach_surface(surface, w, h);
    }

    pub fn detach_surface(&mut self) {
        self.renderer.detach_surface();
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.renderer.resize(w, h);
    }

    pub fn set_paused(&mut self, paused: bool) {
        if let Ok(mut a) = self.audio.lock() {
            a.paused = paused;
        }
        self.vm.videos.set_global_paused(paused);
        if paused {
            self.vm.saves.save_global(&self.vm.persistent);
        }
    }

    pub fn on_screen_mouse_move(&mut self, sx: f32, sy: f32) {
        let (vx, vy) = self.renderer.screen_to_virtual(sx, sy);
        self.vm.on_mouse_move(vx, vy, &mut self.renderer);
    }

    pub fn on_virtual_mouse_move(&mut self, vx: f32, vy: f32) {
        self.vm.on_mouse_move(vx, vy, &mut self.renderer);
    }

    pub fn on_virtual_mouse_delta(&mut self, dx: f32, dy: f32) {
        let spd = self.vm.persistent.config.cursor_speed;
        let nx = self.vm.mouse_x + dx * spd;
        let ny = self.vm.mouse_y + dy * spd;
        self.vm.on_mouse_move(nx, ny, &mut self.renderer);
    }

    pub fn on_screen_left_click(&mut self, sx: f32, sy: f32) {
        let (vx, vy) = self.renderer.screen_to_virtual(sx, sy);
        self.vm.on_left_click(vx, vy, &mut self.renderer);
    }

    pub fn on_virtual_left_click(&mut self, vx: f32, vy: f32) {
        self.vm.on_left_click(vx, vy, &mut self.renderer);
    }

    pub fn on_cursor_click(&mut self) {
        let (vx, vy) = (self.vm.mouse_x, self.vm.mouse_y);
        self.vm.on_left_click(vx, vy, &mut self.renderer);
    }

    pub fn on_right_click(&mut self) {
        self.vm.on_right_click(&mut self.renderer);
    }

    pub fn on_touch_gesture(&mut self, gesture_slot: usize) -> bool {
        self.vm.handle_touch_gesture(gesture_slot, &mut self.renderer)
    }

    pub fn on_screen_touch_hold(&mut self, sx: f32, sy: f32) {
        let (vx, vy) = self.renderer.screen_to_virtual(sx, sy);
        self.vm.on_touch_hold(vx, vy, &mut self.renderer);
    }

    pub fn on_cursor_touch_hold(&mut self) {
        let (vx, vy) = (self.vm.mouse_x, self.vm.mouse_y);
        self.vm.on_touch_hold(vx, vy, &mut self.renderer);
    }

    pub fn on_screen_touch_hold_begin(&mut self, sx: f32, sy: f32) -> bool {
        let (vx, vy) = self.renderer.screen_to_virtual(sx, sy);
        self.vm.on_touch_hold_begin(vx, vy, &mut self.renderer)
    }

    pub fn on_cursor_touch_hold_begin(&mut self) -> bool {
        let (vx, vy) = (self.vm.mouse_x, self.vm.mouse_y);
        self.vm.on_touch_hold_begin(vx, vy, &mut self.renderer)
    }

    pub fn on_screen_touch_hold_move(&mut self, sx: f32, sy: f32) {
        let (vx, vy) = self.renderer.screen_to_virtual(sx, sy);
        self.vm.on_touch_hold_move(vx, vy);
    }

    pub fn on_screen_touch_hold_end(&mut self, sx: f32, sy: f32) -> bool {
        let (vx, vy) = self.renderer.screen_to_virtual(sx, sy);
        self.vm.on_touch_hold_end(vx, vy, &mut self.renderer)
    }

    pub fn on_touch_hold_cancel(&mut self) {
        self.vm.on_touch_hold_cancel();
    }

    pub fn on_mouse_wheel(&mut self, delta_y: f32) {
        self.vm.on_mouse_wheel(delta_y, &mut self.renderer);
    }

    pub fn set_mouse_left_down(&mut self, down: bool) {
        self.vm.set_mouse_left_down(down);
    }

    pub fn on_text_input(&mut self, text: &str) {
        self.vm.on_text_input(text);
    }

    pub fn on_key_backspace(&mut self) {
        self.vm.on_key_backspace();
    }

    pub fn on_key_tab(&mut self) {
        self.vm.on_key_tab();
    }

    pub fn on_key_confirm(&mut self) {
        self.vm.on_key_confirm();
    }

    pub fn take_pending_text_edit(&mut self) -> Option<PendingTextEdit> {
        self.vm.pending_text_edit.take()
    }

    pub fn submit_text_edit(&mut self, field: usize, new_val: &str) {
        self.vm.apply_text_edit(field, new_val);
    }

    pub fn on_key_down(&mut self, key: EngineKey) {
        if matches!(self.vm.overlay, OverlayState::PlayerNameMenu { .. }) {
            match key {
                EngineKey::Enter => self.vm.on_key_confirm(),
                EngineKey::Escape => self.on_right_click(),
                EngineKey::Space => self.vm.on_text_input(" "),
                _ => {}
            }
            return;
        }
        match key {
            EngineKey::Control => self.vm.ctrl_held = true,
            EngineKey::Enter | EngineKey::Space => self.on_cursor_click(),
            EngineKey::Escape => self.on_right_click(),
            EngineKey::PageUp | EngineKey::Up => self.on_mouse_wheel(1.0),
            EngineKey::PageDown | EngineKey::Down => self.on_mouse_wheel(-1.0),
            EngineKey::F5 => self.trigger_action(EngineAction::QuickSave),
            EngineKey::F9 => self.trigger_action(EngineAction::QuickLoad),
            EngineKey::F1 => self.trigger_action(EngineAction::OpenSaveMenu),
            EngineKey::F2 => self.trigger_action(EngineAction::OpenLoadMenu),
        }
    }

    pub fn on_key_up(&mut self, key: EngineKey) {
        if key == EngineKey::Control {
            self.vm.ctrl_held = false;
        }
    }

    pub fn trigger_action(&mut self, action: EngineAction) {
        match action {
            EngineAction::OpenSystemMenu => {
                if self.vm.overlay == OverlayState::SystemMenu {
                    self.vm.overlay = OverlayState::None;
                } else if self.vm.is_adv_menu_allowed() {
                    self.vm.overlay = OverlayState::SystemMenu;
                }
            }
            EngineAction::OpenSaveMenu => {
                if self.vm.save_enabled && self.vm.is_adv_menu_allowed() {
                    self.vm.overlay = OverlayState::SaveMenu {
                        page: 0,
                        tool_mode: crate::scene::SaveToolMode::Normal,
                        move_src: None,
                    };
                }
            }
            EngineAction::OpenLoadMenu => {
                if self.vm.is_adv_menu_allowed() {
                    self.vm.overlay = OverlayState::LoadMenu {
                        page: 0,
                        tool_mode: crate::scene::SaveToolMode::Normal,
                        move_src: None,
                    };
                }
            }
            EngineAction::OpenBackLog => {
                if self.vm.is_adv_menu_allowed() && !self.vm.backlog.is_empty() {
                    self.vm.overlay = OverlayState::BackLog { scroll: 0 };
                }
            }
            EngineAction::OpenConfigMenu => {
                if self.vm.is_adv_menu_allowed() {
                    self.vm.overlay = OverlayState::ConfigMenu { tab: 0 };
                }
            }
            EngineAction::ToggleAuto => {
                if self.vm.is_adv_menu_allowed() && self.vm.message.window_open {
                    self.vm.auto_mode = !self.vm.auto_mode;
                    self.vm.skip_mode = false;
                }
            }
            EngineAction::ToggleSkip => {
                if self.vm.is_adv_menu_allowed() {
                    self.vm.skip_mode = !self.vm.skip_mode;
                    self.vm.auto_mode = false;
                }
            }
            EngineAction::ToggleHideWindow => {
                if self.vm.is_adv_menu_allowed() && self.vm.message.window_open {
                    self.vm.message.window_hidden_by_user = !self.vm.message.window_hidden_by_user;
                }
            }
            EngineAction::ToggleCursorMode => {
                self.vm.persistent.config.cursor_mode = !self.vm.persistent.config.cursor_mode;
                if self.vm.persistent.config.cursor_mode {
                    self.vm.touch_hold_hud.active = false;
                    self.vm.touch_hold_hud.selected_dir = None;
                    self.vm.touch_bars_pinned = false;
                }
                self.vm.saves.save_global(&self.vm.persistent);
            }
            EngineAction::QuickSave => {
                if self.vm.save_enabled && self.vm.is_adv_menu_allowed() {
                    self.vm.pending_save_slot = Some(144);
                }
            }
            EngineAction::QuickLoad => {
                if self.vm.is_adv_menu_allowed() && self.vm.saves.has_slot(144) {
                    self.vm.load_from_slot(144);
                }
            }
            EngineAction::ReturnTitle => {
                if self.vm.return_title_enabled && self.vm.is_adv_menu_allowed() {
                    self.vm.overlay = OverlayState::CheckWindow {
                        anim_idx: 12,
                        prompt: "Return to Title Screen?".into(),
                        action: CheckWindowAction::ReturnTitle,
                    };
                }
            }
            EngineAction::Cancel => self.on_right_click(),
            EngineAction::Advance => self.on_cursor_click(),
        }
    }
}
