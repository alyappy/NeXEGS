use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use clap::Parser;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use nexas_assets::TextEncoding;
use nexas_vm::{AudioMixer, EngineAction, EngineKey, NexasEngine, OverlayState, RenderBackend};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

#[derive(Parser, Debug)]
#[command(
    name = "nexegs",
    about = "NeXEGS: cross-platform native Rust runtime for NeXAS visual novels"
)]
struct Args {
    /// Path to the NeXAS game directory containing System.dat / .pac files
    game_dir: PathBuf,

    /// Text encoding override (auto, sjis, utf8, gbk, big5, cp949, cp1252, cp1251, eucjp)
    #[arg(long, default_value = "auto")]
    encoding: String,

    /// Graphics backend (auto, vulkan, opengl, dx12)
    #[arg(long, default_value = "auto")]
    renderer: String,

    /// Save data directory override
    #[arg(long)]
    save_dir: Option<PathBuf>,

    /// Run headless GPU verification (boots to Title, hovers/clicks Start, captures PNGs)
    #[arg(long)]
    headless_verify: Option<PathBuf>,
}

fn start_desktop_audio(mixer: Arc<Mutex<AudioMixer>>) -> Option<cpal::Stream> {
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let config = device.default_output_config().ok()?;
    let sample_rate = config.sample_rate().0;
    let channels = config.channels() as usize;
    let stream_cfg: cpal::StreamConfig = config.clone().into();
    let err_fn = |err| log::warn!("cpal stream error: {err}");

    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &stream_cfg,
            move |data: &mut [f32], _| {
                let frames = data.len() / channels.max(1);
                let mut stereo = vec![0.0f32; frames * 2];
                if let Ok(mut m) = mixer.lock() {
                    m.mix_interleaved_f32(&mut stereo, sample_rate);
                }
                for f in 0..frames {
                    let l = stereo[f * 2];
                    let r = stereo[f * 2 + 1];
                    if channels == 1 {
                        data[f] = (l + r) * 0.5;
                    } else {
                        data[f * channels] = l;
                        data[f * channels + 1] = r;
                        for c in 2..channels {
                            data[f * channels + c] = 0.0;
                        }
                    }
                }
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            &stream_cfg,
            move |data: &mut [i16], _| {
                let frames = data.len() / channels.max(1);
                let mut stereo = vec![0.0f32; frames * 2];
                if let Ok(mut m) = mixer.lock() {
                    m.mix_interleaved_f32(&mut stereo, sample_rate);
                }
                for f in 0..frames {
                    let l = (stereo[f * 2].clamp(-1.0, 1.0) * 32767.0) as i16;
                    let r = (stereo[f * 2 + 1].clamp(-1.0, 1.0) * 32767.0) as i16;
                    if channels == 1 {
                        data[f] = ((l as i32 + r as i32) / 2) as i16;
                    } else {
                        data[f * channels] = l;
                        data[f * channels + 1] = r;
                        for c in 2..channels {
                            data[f * channels + c] = 0;
                        }
                    }
                }
            },
            err_fn,
            None,
        ),
        _ => return None,
    }
    .ok()?;

    stream.play().ok()?;
    Some(stream)
}

fn run_headless_verify(args: &Args, out_dir: &PathBuf) -> Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let enc = TextEncoding::from_name(&args.encoding);
    let backend = RenderBackend::from_name(&args.renderer);
    let mut engine = NexasEngine::open_with_backend(
        &args.game_dir,
        args.save_dir.clone(),
        enc,
        backend,
        None,
    )
    .map_err(|e| anyhow::anyhow!(e))?;

    println!(
        "=== Headless Verify: {} ({}x{}, backend={}) ===",
        engine.title(),
        engine.virtual_size().0,
        engine.virtual_size().1,
        engine.renderer.active_backend_name()
    );

    // 1. Fast-forward intro until Title SelectButton (or first interactive prompt)
    engine.vm.fast_forward_waits = true;
    for _ in 0..240 {
        engine.step(33.0);
        if engine.vm.select_btn.active || engine.vm.message.waiting_click {
            break;
        }
    }
    // Render one warm-up frame so textures & SPMs are loaded, then settle animations
    engine.vm.fast_forward_waits = false;
    for _ in 0..30 {
        engine.step(33.0);
    }

    // If Title screen has any active background movie objects (e.g. Aonatsu opn.dat, Seifuku Opening.wmv),
    // wait for background loading/decoding and advance into a clear mid-clip frame.
    for id in engine.vm.videos.active_ids() {
        if let Some(p) = engine.vm.videos.get(id) {
            p.seek_advance_for_verify(4.5, 15_000);
            let (mw, mh) = p.dimensions();
            println!("Title video active: id={id} ({mw}x{mh}) ready={}", p.is_ready());
        }
    }

    // Discover clickable buttons on Title screen
    let btn_keys: Vec<(i64, i32)> = engine
        .vm
        .objects
        .iter()
        .filter(|(_, o)| o.is_button && o.button_selectable && !o.hidden)
        .map(|(&k, o)| (k, o.id))
        .collect();
    println!(
        "Title state: script={} bank={} select_btn={} buttons={:?} total_objs={}",
        engine.vm.cur_script_name,
        engine.vm.cur_bank,
        engine.vm.select_btn.active,
        btn_keys.iter().map(|&(_, id)| id).collect::<Vec<_>>(),
        engine.vm.objects.len()
    );

    // Pick the first button (typically NEW GAME / START) and hover over its exact center.
    let mut click_pos = None;
    if let Some(&(first_key, first_btn)) = btn_keys.first() {
        let obj_clone = engine.vm.objects.get(&first_key).cloned();
        if let Some(obj) = obj_clone {
            let (rx, ry, rw, rh) = engine.vm.object_screen_rect(&obj, &mut engine.renderer);
            let cx = rx + rw * 0.5;
            let cy = ry + rh * 0.5;
            println!(
                "Hovering button id={first_btn} rect=({rx:.1},{ry:.1},{rw:.1}x{rh:.1}) center=({cx:.1},{cy:.1})"
            );
            engine.on_virtual_mouse_move(cx, cy);
            for _ in 0..10 {
                engine.step(33.0);
            }
            click_pos = Some((cx, cy));
        }
    }

    let title_png = out_dir.join("title.png");
    engine
        .save_screenshot_png(&title_png)
        .map_err(|e| anyhow::anyhow!(e))?;
    println!("Saved {}", title_png.display());

    // 2. Click the hovered Start button (verifying button stays clickable even when alpha==0 after hover.)
    if let Some((cx, cy)) = click_pos {
        let hit_before_click = engine
            .vm
            .hit_test_button_object(cx, cy, &mut engine.renderer);
        println!("Hit-test while hovered (MUST NOT be -1!): id={hit_before_click}");
        engine.on_virtual_left_click(cx, cy);
    }

    // Advance into gameplay until we see a real dialogue line (and preferably a background + stand.)
    engine.vm.fast_forward_waits = true;
    let mut dialogue_steps = 0;
    for _ in 0..600 {
        engine.step(33.0);
        if engine.vm.message.waiting_click && !engine.vm.message.parsed.text.is_empty() {
            dialogue_steps += 1;
            let has_bg = engine
                .vm
                .planes
                .values()
                .any(|p| p.visible && !p.base_file.is_empty());
            let has_stand_or_face =
                !engine.vm.stands.is_empty() || !engine.vm.message.face_file.is_empty();
            if (has_bg && has_stand_or_face && dialogue_steps >= 2) || dialogue_steps >= 18 {
                break;
            }
            // Click to advance to next dialogue line
            engine.on_cursor_click();
            engine.on_cursor_click();
        } else if engine.vm.waiting_choice {
            let rects = engine.vm.choice_rects();
            if let Some(&(x, y, w, h)) = rects.first() {
                engine.on_virtual_left_click(x + w * 0.5, y + h * 0.5);
            }
        } else if engine.vm.select_btn.active {
            // If game opened a secondary title submenu or confirmation, click first button
            let b_opt = engine
                .vm
                .objects
                .values()
                .find(|o| o.is_button && o.button_selectable && !o.hidden)
                .cloned();
            if let Some(b) = b_opt {
                let (rx, ry, rw, rh) = engine.vm.object_screen_rect(&b, &mut engine.renderer);
                engine.on_virtual_left_click(rx + rw * 0.5, ry + rh * 0.5);
            }
        }
    }

    // Reveal full message cleanly and render gameplay screenshot
    engine.vm.fast_forward_waits = false;
    engine.vm.message.revealed_chars = engine.vm.message.parsed.total_chars as f32;
    engine.step(16.0);
    println!(
        "Gameplay state: script={} bank={} win_type={} face_x={} face_y={} msg_win=({},{}) msg_fonts={:?}",
        engine.vm.cur_script_name,
        engine.vm.cur_bank,
        engine.vm.message.window_type,
        engine.vm.db.ui.face_x,
        engine.vm.db.ui.face_y,
        engine.vm.db.ui.msg_win_x,
        engine.vm.db.ui.msg_win_y,
        engine.vm.db.ui.msg_fonts.iter().map(|f| f.height).collect::<Vec<_>>(),
    );
    for (pid, pl) in &engine.vm.planes {
        println!(
            "   plane[{pid}]: vis={} file={:?} vis_no={} rgb=({},{},{}) move=({:.1},{:.1}) plane_xy=({:.1},{:.1}) zoom=({:.1},{:.1}) fade={:.1}",
            pl.visible, pl.base_file, pl.visual_no, pl.visual_r, pl.visual_g, pl.visual_b,
            pl.move_x.value(), pl.move_y.value(), pl.plane_x.value(), pl.plane_y.value(),
            pl.zoom_x.value(), pl.zoom_y.value(), pl.fade_param.value()
        );
    }
    for st in engine.vm.stands.values() {
        let b = engine.renderer.get_spm(&st.spm_file).map(|m| m.get_bounds(st.anim_no, st.pat_no)).unwrap_or_default();
        println!(
            "   stand[p{},{}]: no={} spm={:?} anim={} pat={} base=({:.1},{:.1}) move=({:.1},{:.1}) fade={:.1} bounds=({},{},{},{})",
            st.plane_id, st.slot, st.stand_no, st.spm_file, st.anim_no, st.pat_no, st.base_x, st.base_y,
            st.move_x.value(), st.move_y.value(), st.fade_param.value(), b.left, b.top, b.right, b.bottom
        );
    }
    let (p0_sx, p0_sy) = engine
        .vm
        .planes
        .get(&0)
        .map(|p| (p.scroll_x.value(), p.scroll_y.value()))
        .unwrap_or((0.0, 0.0));
    println!(
        "   effects: scroll=({:.1},{:.1}) fade={:.1} flash={:.1} | face={:?} speaker={:?} text={:?}",
        p0_sx,
        p0_sy,
        engine.vm.effects.fade_level.value(),
        engine.vm.effects.flash_level.value(),
        engine.vm.message.face_file,
        engine.vm.message.parsed.speaker,
        engine.vm.message.parsed.text.chars().take(48).collect::<String>()
    );
    println!(
        "   save_ui: slot_wh=({}x{}) thumb=({},{},{}x{}) btns={:?}",
        engine.vm.db.ui.save_slot_w, engine.vm.db.ui.save_slot_h,
        engine.vm.db.ui.save_thumb_x, engine.vm.db.ui.save_thumb_y,
        engine.vm.db.ui.save_thumb_w, engine.vm.db.ui.save_thumb_h,
        engine.vm.db.ui.save_slot_buttons.iter().take(6).map(|b| (b.x, b.y)).collect::<Vec<_>>()
    );
    let gameplay_png = out_dir.join("gameplay.png");
    engine
        .save_screenshot_png(&gameplay_png)
        .map_err(|e| anyhow::anyhow!(e))?;
    println!("Saved {}", gameplay_png.display());

    // 3. Test Save + Native SaveMenu rendering with real captured thumbnail.
    engine.vm.pending_save_slot = Some(0);
    engine.step(16.0);
    engine.vm.overlay = OverlayState::SaveMenu {
        page: 0,
        tool_mode: nexas_vm::SaveToolMode::Normal,
        move_src: None,
    };
    engine.step(16.0);
    let savemenu_png = out_dir.join("savemenu.png");
    engine
        .save_screenshot_png(&savemenu_png)
        .map_err(|e| anyhow::anyhow!(e))?;
    println!("Saved {}", savemenu_png.display());

    Ok(())
}

struct DesktopApp {
    args: Args,
    window: Option<Arc<Window>>,
    engine: Option<NexasEngine>,
    _audio_stream: Option<cpal::Stream>,
    last_frame: Instant,
}

impl ApplicationHandler for DesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("NeXEGS")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        window.set_cursor_visible(false);

        let size = window.inner_size();
        let requested_backend = RenderBackend::from_name(&self.args.renderer);
        let create_inst_surf = |b: RenderBackend| {
            let inst = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends: b.to_wgpu_backends(),
                ..Default::default()
            });
            let surf = inst.create_surface(Arc::clone(&window)).ok()?;
            Some((inst, surf))
        };
        let (instance, surface) = create_inst_surf(requested_backend)
            .or_else(|| {
                if requested_backend != RenderBackend::Auto {
                    log::warn!(
                        "Requested renderer {:?} surface creation failed; falling back to Auto",
                        requested_backend
                    );
                    create_inst_surf(RenderBackend::Auto)
                } else {
                    None
                }
            })
            .expect("create wgpu surface");

        let enc = TextEncoding::from_name(&self.args.encoding);
        match NexasEngine::open_with_backend(
            &self.args.game_dir,
            self.args.save_dir.clone(),
            enc,
            requested_backend,
            Some((instance, surface, size.width.max(1), size.height.max(1))),
        ) {
            Ok(engine) => {
                window.set_title(&format!(
                    "{} - NeXEGS [{}]",
                    engine.title(),
                    engine.renderer.active_backend_name()
                ));
                self._audio_stream = start_desktop_audio(Arc::clone(&engine.audio));
                self.engine = Some(engine);
                self.window = Some(window);
                self.last_frame = Instant::now();
            }
            Err(e) => {
                eprintln!("Failed to launch NeXAS game: {e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                engine.set_paused(true);
                event_loop.exit();
            }
            WindowEvent::Resized(sz) => {
                engine.resize(sz.width, sz.height);
            }
            WindowEvent::CursorMoved { position, .. } => {
                engine.on_screen_mouse_move(position.x as f32, position.y as f32);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    engine.set_mouse_left_down(state == ElementState::Pressed);
                }
                if state == ElementState::Pressed {
                    match button {
                        MouseButton::Left => engine.on_cursor_click(),
                        MouseButton::Right => engine.on_right_click(),
                        _ => {}
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                engine.on_mouse_wheel(dy);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if matches!(engine.vm.overlay, OverlayState::PlayerNameMenu { .. }) {
                    if pressed {
                        if let PhysicalKey::Code(code) = event.physical_key {
                            match code {
                                KeyCode::Backspace => {
                                    engine.on_key_backspace();
                                    return;
                                }
                                KeyCode::Tab => {
                                    engine.on_key_tab();
                                    return;
                                }
                                KeyCode::Enter => {
                                    engine.on_key_confirm();
                                    return;
                                }
                                KeyCode::Escape => {
                                    engine.on_right_click();
                                    return;
                                }
                                _ => {}
                            }
                        }
                        if let Some(txt) = &event.text {
                            if !txt.is_empty() {
                                engine.on_text_input(txt);
                            }
                        }
                    }
                    return;
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::ControlLeft | KeyCode::ControlRight => {
                            if pressed {
                                engine.on_key_down(EngineKey::Control);
                            } else {
                                engine.on_key_up(EngineKey::Control);
                            }
                        }
                        KeyCode::Enter | KeyCode::Space if pressed => {
                            engine.on_key_down(EngineKey::Enter);
                        }
                        KeyCode::Escape if pressed => engine.on_key_down(EngineKey::Escape),
                        KeyCode::PageUp | KeyCode::ArrowUp if pressed => {
                            engine.on_key_down(EngineKey::PageUp);
                        }
                        KeyCode::PageDown | KeyCode::ArrowDown if pressed => {
                            engine.on_key_down(EngineKey::PageDown);
                        }
                        KeyCode::KeyA if pressed => engine.trigger_action(EngineAction::ToggleAuto),
                        KeyCode::KeyS if pressed => engine.trigger_action(EngineAction::ToggleSkip),
                        KeyCode::KeyH if pressed => {
                            engine.trigger_action(EngineAction::ToggleHideWindow);
                        }
                        KeyCode::KeyB if pressed => engine.trigger_action(EngineAction::OpenBackLog),
                        KeyCode::F1 if pressed => engine.on_key_down(EngineKey::F1),
                        KeyCode::F2 if pressed => engine.on_key_down(EngineKey::F2),
                        KeyCode::F5 if pressed => engine.on_key_down(EngineKey::F5),
                        KeyCode::F9 if pressed => engine.on_key_down(EngineKey::F9),
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt_ms = (now - self.last_frame).as_secs_f32() * 1000.0;
                self.last_frame = now;
                engine.step(dt_ms);
                engine.render();
                if engine.vm.exit_requested {
                    engine.set_paused(true);
                    event_loop.exit();
                } else if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = Args::parse();

    if let Some(out_dir) = &args.headless_verify {
        return run_headless_verify(&args, out_dir);
    }

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = DesktopApp {
        args,
        window: None,
        engine: None,
        _audio_stream: None,
        last_frame: Instant::now(),
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}
