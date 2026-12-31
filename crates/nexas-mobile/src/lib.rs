//! Android JNI cdylib runtime (`libnexegs_mobile.so`).
//! Renders via `wgpu` on `ANativeWindow` (Vulkan or OpenGL ES 3.0) with NDK `libaaudio.so`.

pub mod aaudio;

#[cfg(target_os = "android")]
mod android_jni {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::ptr::NonNull;
    use std::sync::Arc;

    use jni::objects::{JClass, JObject, JString};
    use jni::sys::{jboolean, jfloat, jint, jlong, jstring, JNI_FALSE, JNI_TRUE};
    use jni::JNIEnv;
    use nexas_assets::{inspect_game_folder, TextEncoding};
    use nexas_vm::{EngineAction, NexasEngine, OverlayState, RenderBackend};
    use raw_window_handle::{
        AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
    };

    use crate::aaudio::AndroidAudioOutput;

    #[link(name = "android")]
    extern "C" {
        fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
        fn ANativeWindow_release(window: *mut c_void);
        fn ANativeWindow_getWidth(window: *mut c_void) -> i32;
        fn ANativeWindow_getHeight(window: *mut c_void) -> i32;
    }

    struct MobileHandle {
        engine: NexasEngine,
        audio_out: Option<AndroidAudioOutput>,
        native_window: Option<NonNull<c_void>>,
    }

    impl MobileHandle {
        fn detach_window(&mut self) {
            // Drop wgpu::Surface before releasing ANativeWindow.
            self.engine.detach_surface();
            if let Some(win) = self.native_window.take() {
                unsafe {
                    ANativeWindow_release(win.as_ptr());
                }
            }
        }
    }

    impl Drop for MobileHandle {
        fn drop(&mut self) {
            self.engine.set_paused(true);
            self.audio_out = None;
            self.detach_window();
        }
    }

    fn get_jstring(env: &mut JNIEnv<'_>, s: JString<'_>) -> String {
        if s.is_null() {
            return String::new();
        }
        env.get_string(&s).map(|j| j.into()).unwrap_or_default()
    }

    fn to_jstring(env: &mut JNIEnv<'_>, s: &str) -> jstring {
        env.new_string(s)
            .map(|j| j.into_raw())
            .unwrap_or(std::ptr::null_mut())
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeInit(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
    ) {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("NeXEGS"),
        );
        log::info!("NeXEGS Android native runtime initialized");
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeInspectFolder(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        game_dir: JString<'_>,
    ) -> jstring {
        let dir = get_jstring(&mut env, game_dir);
        let info = inspect_game_folder(&dir);
        let json = serde_json::json!({
            "valid": info.valid,
            "title": info.title,
            "width": info.screen_width,
            "height": info.screen_height,
            "isUtf8": info.is_utf8,
            "encoding": info.detected_encoding.id(),
            "scriptPacks": info.script_packs,
            "pacCount": info.pac_count,
            "entryCount": info.total_entries,
        })
        .to_string();
        to_jstring(&mut env, &json)
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeCreate(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        game_dir: JString<'_>,
        save_dir: JString<'_>,
        encoding: JString<'_>,
        script_pack: JString<'_>,
        renderer_name: JString<'_>,
        cursor_mode: jboolean,
        cursor_speed: jfloat,
    ) -> jlong {
        let gdir = get_jstring(&mut env, game_dir);
        let sdir = get_jstring(&mut env, save_dir);
        let enc_str = get_jstring(&mut env, encoding);
        let spack = get_jstring(&mut env, script_pack);
        let rend_str = get_jstring(&mut env, renderer_name);

        let enc = TextEncoding::from_name(&enc_str);
        let backend = RenderBackend::from_name(&rend_str);
        let save_path = if sdir.is_empty() {
            None
        } else {
            Some(PathBuf::from(sdir))
        };
        let spack_opt = if spack.is_empty() {
            None
        } else {
            Some(spack.as_str())
        };

        match NexasEngine::open_with_backend(&gdir, save_path, enc, spack_opt, backend, None) {
            Ok(mut engine) => {
                log::info!(
                    "Opened {} with GPU backend {} (requested {:?})",
                    engine.title(),
                    engine.renderer.active_backend_name(),
                    backend
                );
                engine.vm.persistent.config.cursor_mode = cursor_mode != JNI_FALSE;
                engine.vm.persistent.config.cursor_speed = cursor_speed.clamp(0.4, 3.5);
                let audio_out = AndroidAudioOutput::start(Arc::clone(&engine.audio));
                let handle = Box::new(MobileHandle {
                    engine,
                    audio_out,
                    native_window: None,
                });
                Box::into_raw(handle) as jlong
            }
            Err(e) => {
                log::error!("NexasEngine::open_with_backend failed for {gdir}: {e}");
                0
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeSetSurface(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        surface_obj: JObject<'_>,
        width: jint,
        height: jint,
    ) {
        if handle == 0 || surface_obj.is_null() {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.detach_window();

        let win_ptr = unsafe {
            ANativeWindow_fromSurface(env.get_raw() as *mut c_void, surface_obj.as_raw() as *mut c_void)
        };
        let Some(nn_win) = NonNull::new(win_ptr) else {
            log::error!("ANativeWindow_fromSurface returned null");
            return;
        };

        let w = if width > 0 {
            width as u32
        } else {
            unsafe { ANativeWindow_getWidth(nn_win.as_ptr()).max(1) as u32 }
        };
        let hh = if height > 0 {
            height as u32
        } else {
            unsafe { ANativeWindow_getHeight(nn_win.as_ptr()).max(1) as u32 }
        };

        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: RawDisplayHandle::Android(AndroidDisplayHandle::new()),
            raw_window_handle: RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(nn_win)),
        };

        match unsafe { h.engine.renderer.instance.create_surface_unsafe(target) } {
            Ok(wgpu_surface) => {
                h.native_window = Some(nn_win);
                h.engine.attach_surface(wgpu_surface, w, hh);
                log::info!(
                    "Attached Android wgpu surface ({w}x{hh}, {})",
                    h.engine.renderer.active_backend_name()
                );
            }
            Err(e) => {
                log::error!("create_surface_unsafe failed: {e}");
                unsafe { ANativeWindow_release(nn_win.as_ptr()) };
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeResize(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        width: jint,
        height: jint,
    ) {
        if handle == 0 || width <= 0 || height <= 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.resize(width as u32, height as u32);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeDetachSurface(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.detach_window();
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeStepAndRender(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        dt_ms: jfloat,
    ) -> jboolean {
        if handle == 0 {
            return JNI_FALSE;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.step(dt_ms);
        if h.native_window.is_some() {
            h.engine.render();
        }
        if h.engine.vm.exit_requested {
            JNI_FALSE
        } else {
            JNI_TRUE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativePointerMove(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sx: jfloat,
        sy: jfloat,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.on_screen_mouse_move(sx, sy);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeCursorDelta(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        dx: jfloat,
        dy: jfloat,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        let scale_x = h.engine.renderer.virtual_w as f32 / h.engine.renderer.output_w.max(1) as f32;
        let scale_y = h.engine.renderer.virtual_h as f32 / h.engine.renderer.output_h.max(1) as f32;
        h.engine.on_virtual_mouse_delta(dx * scale_x, dy * scale_y);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativePointerClick(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sx: jfloat,
        sy: jfloat,
        use_cursor_pos: jboolean,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        if use_cursor_pos != JNI_FALSE {
            h.engine.on_cursor_click();
        } else {
            h.engine.on_screen_left_click(sx, sy);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeRightClick(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.on_right_click();
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeTouchGesture(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        gesture_slot: jint,
    ) -> jboolean {
        if handle == 0 || gesture_slot < 0 {
            return JNI_FALSE;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        if h.engine.on_touch_gesture(gesture_slot as usize) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeTouchHold(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sx: jfloat,
        sy: jfloat,
        use_cursor_pos: jboolean,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        if use_cursor_pos != JNI_FALSE {
            h.engine.on_cursor_touch_hold();
        } else {
            h.engine.on_screen_touch_hold(sx, sy);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeTouchHoldBegin(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sx: jfloat,
        sy: jfloat,
        use_cursor_pos: jboolean,
    ) -> jboolean {
        if handle == 0 {
            return JNI_FALSE;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        let opened = if use_cursor_pos != JNI_FALSE {
            h.engine.on_cursor_touch_hold_begin()
        } else {
            h.engine.on_screen_touch_hold_begin(sx, sy)
        };
        if opened { JNI_TRUE } else { JNI_FALSE }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeTouchHoldMove(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sx: jfloat,
        sy: jfloat,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.on_screen_touch_hold_move(sx, sy);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeTouchHoldEnd(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sx: jfloat,
        sy: jfloat,
    ) -> jboolean {
        if handle == 0 {
            return JNI_FALSE;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        if h.engine.on_screen_touch_hold_end(sx, sy) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeTouchHoldCancel(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.on_touch_hold_cancel();
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeSetMouseDown(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        down: jboolean,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.set_mouse_left_down(down != JNI_FALSE);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeWheel(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        delta_y: jfloat,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.on_mouse_wheel(delta_y);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeAction(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        action_id: jint,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        let act = match action_id {
            1 => EngineAction::OpenSystemMenu,
            2 => EngineAction::OpenSaveMenu,
            3 => EngineAction::OpenLoadMenu,
            4 => EngineAction::OpenBackLog,
            5 => EngineAction::OpenConfigMenu,
            6 => EngineAction::ToggleAuto,
            7 => EngineAction::ToggleSkip,
            8 => EngineAction::ToggleHideWindow,
            9 => EngineAction::ToggleCursorMode,
            10 => EngineAction::QuickSave,
            11 => EngineAction::QuickLoad,
            12 => EngineAction::ReturnTitle,
            13 => EngineAction::Cancel,
            14 => EngineAction::Advance,
            _ => return,
        };
        h.engine.trigger_action(act);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeSetPaused(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        paused: jboolean,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        let p = paused != JNI_FALSE;
        h.engine.set_paused(p);
        if let Some(a) = &h.audio_out {
            a.set_paused(p);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeSetCursorMode(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        cursor_mode: jboolean,
        cursor_speed: jfloat,
    ) {
        if handle == 0 {
            return;
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        let cm = cursor_mode != JNI_FALSE;
        h.engine.vm.persistent.config.cursor_mode = cm;
        h.engine.vm.persistent.config.cursor_speed = cursor_speed.clamp(0.4, 3.5);
        if cm {
            h.engine.vm.touch_hold_hud.active = false;
            h.engine.vm.touch_hold_hud.selected_dir = None;
            h.engine.vm.touch_bars_pinned = false;
        }
        h.engine.vm.saves.save_global(&h.engine.vm.persistent);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeGetBackendName(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jstring {
        if handle == 0 {
            return to_jstring(&mut env, "Unknown");
        }
        let h = unsafe { &*(handle as *const MobileHandle) };
        to_jstring(&mut env, h.engine.renderer.active_backend_name())
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeGetStatusJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jstring {
        if handle == 0 {
            return to_jstring(&mut env, "{}");
        }
        let h = unsafe { &*(handle as *const MobileHandle) };
        let json = serde_json::json!({
            "autoMode": h.engine.vm.auto_mode,
            "skipMode": h.engine.vm.skip_mode,
            "cursorMode": h.engine.vm.persistent.config.cursor_mode,
            "windowHidden": h.engine.vm.message.window_hidden_by_user,
            "overlayOpen": h.engine.vm.overlay != OverlayState::None,
            "backend": h.engine.renderer.active_backend_name(),
        })
        .to_string();
        to_jstring(&mut env, &json)
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativePollTextEditJson(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jstring {
        if handle == 0 {
            return std::ptr::null_mut();
        }
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        if let Some(req) = h.engine.take_pending_text_edit() {
            let json = serde_json::json!({
                "field": req.field,
                "title": req.title,
                "current": req.current,
                "maxLen": req.max_len,
            })
            .to_string();
            to_jstring(&mut env, &json)
        } else {
            std::ptr::null_mut()
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeSubmitTextEdit(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        field: jint,
        text: JString<'_>,
    ) {
        if handle == 0 || field < 0 {
            return;
        }
        let val = get_jstring(&mut env, text);
        let h = unsafe { &mut *(handle as *mut MobileHandle) };
        h.engine.submit_text_edit(field as usize, &val);
    }

    #[no_mangle]
    pub extern "system" fn Java_com_nexegs_app_NativeEngine_nativeDestroy(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) {
        if handle == 0 {
            return;
        }
        unsafe {
            drop(Box::from_raw(handle as *mut MobileHandle));
        }
    }
}
