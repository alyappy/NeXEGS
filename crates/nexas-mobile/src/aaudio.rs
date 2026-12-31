#[cfg(target_os = "android")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use nexas_vm::AudioMixer;

    #[repr(C)]
    struct AAudioStreamBuilder {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct AAudioStream {
        _private: [u8; 0],
    }

    type AAudioDataCallback = extern "C" fn(
        stream: *mut AAudioStream,
        user_data: *mut c_void,
        audio_data: *mut c_void,
        num_frames: i32,
    ) -> i32;

    const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
    const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
    const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;
    /// Exact NDK `AAudio.h` enum values (`AAUDIO_PERFORMANCE_MODE_NONE = 10`,
    /// `POWER_SAVING = 11`, `LOW_LATENCY = 12`). Passing `0` fails `openStream` with
    /// `AAUDIO_ERROR_ILLEGAL_ARGUMENT` and silences all audio.
    const AAUDIO_PERFORMANCE_MODE_NONE: i32 = 10;
    const AAUDIO_CALLBACK_RESULT_CONTINUE: i32 = 0;

    #[link(name = "aaudio")]
    extern "C" {
        fn AAudio_createStreamBuilder(builder: *mut *mut AAudioStreamBuilder) -> i32;
        fn AAudioStreamBuilder_setDirection(builder: *mut AAudioStreamBuilder, direction: i32);
        fn AAudioStreamBuilder_setSharingMode(builder: *mut AAudioStreamBuilder, mode: i32);
        fn AAudioStreamBuilder_setFormat(builder: *mut AAudioStreamBuilder, format: i32);
        fn AAudioStreamBuilder_setChannelCount(builder: *mut AAudioStreamBuilder, count: i32);
        fn AAudioStreamBuilder_setSampleRate(builder: *mut AAudioStreamBuilder, sample_rate: i32);
        fn AAudioStreamBuilder_setPerformanceMode(builder: *mut AAudioStreamBuilder, mode: i32);
        fn AAudioStreamBuilder_setDataCallback(
            builder: *mut AAudioStreamBuilder,
            cb: AAudioDataCallback,
            user_data: *mut c_void,
        );
        fn AAudioStreamBuilder_openStream(
            builder: *mut AAudioStreamBuilder,
            stream: *mut *mut AAudioStream,
        ) -> i32;
        fn AAudioStreamBuilder_delete(builder: *mut AAudioStreamBuilder) -> i32;
        fn AAudioStream_getSampleRate(stream: *mut AAudioStream) -> i32;
        fn AAudioStream_getFramesPerBurst(stream: *mut AAudioStream) -> i32;
        fn AAudioStream_getBufferCapacityInFrames(stream: *mut AAudioStream) -> i32;
        fn AAudioStream_setBufferSizeInFrames(stream: *mut AAudioStream, num_frames: i32) -> i32;
        fn AAudioStream_requestStart(stream: *mut AAudioStream) -> i32;
        fn AAudioStream_requestPause(stream: *mut AAudioStream) -> i32;
        fn AAudioStream_requestStop(stream: *mut AAudioStream) -> i32;
        fn AAudioStream_close(stream: *mut AAudioStream) -> i32;
    }

    struct CallbackCtx {
        mixer: Arc<Mutex<AudioMixer>>,
        sample_rate: u32,
    }

    extern "C" fn data_callback(
        _stream: *mut AAudioStream,
        user_data: *mut c_void,
        audio_data: *mut c_void,
        num_frames: i32,
    ) -> i32 {
        if user_data.is_null() || audio_data.is_null() || num_frames <= 0 {
            return AAUDIO_CALLBACK_RESULT_CONTINUE;
        }
        unsafe {
            let ctx = &*(user_data as *const CallbackCtx);
            let slice =
                std::slice::from_raw_parts_mut(audio_data as *mut f32, (num_frames as usize) * 2);
            // Block briefly on lock contention rather than zero-filling output buffers,
            // which otherwise causes audible crackling when movie PCM frames are pushed.
            match ctx.mixer.lock() {
                Ok(mut mixer) => mixer.mix_interleaved_f32(slice, ctx.sample_rate),
                Err(poisoned) => poisoned.into_inner().mix_interleaved_f32(slice, ctx.sample_rate),
            }
        }
        AAUDIO_CALLBACK_RESULT_CONTINUE
    }

    pub struct AndroidAudioOutput {
        stream: *mut AAudioStream,
        ctx_ptr: *mut CallbackCtx,
        paused: AtomicBool,
    }

    unsafe impl Send for AndroidAudioOutput {}

    impl AndroidAudioOutput {
        unsafe fn try_open_stream(
            ctx_ptr: *mut CallbackCtx,
            sample_rate: Option<i32>,
        ) -> Result<*mut AAudioStream, i32> {
            let mut builder: *mut AAudioStreamBuilder = ptr::null_mut();
            let brc = AAudio_createStreamBuilder(&mut builder);
            if brc != 0 || builder.is_null() {
                return Err(brc);
            }
            AAudioStreamBuilder_setDirection(builder, AAUDIO_DIRECTION_OUTPUT);
            AAudioStreamBuilder_setSharingMode(builder, AAUDIO_SHARING_MODE_SHARED);
            AAudioStreamBuilder_setFormat(builder, AAUDIO_FORMAT_PCM_FLOAT);
            AAudioStreamBuilder_setChannelCount(builder, 2);
            if let Some(sr) = sample_rate {
                AAudioStreamBuilder_setSampleRate(builder, sr);
            }
            AAudioStreamBuilder_setPerformanceMode(builder, AAUDIO_PERFORMANCE_MODE_NONE);
            AAudioStreamBuilder_setDataCallback(builder, data_callback, ctx_ptr as *mut c_void);

            let mut stream: *mut AAudioStream = ptr::null_mut();
            let rc = AAudioStreamBuilder_openStream(builder, &mut stream);
            AAudioStreamBuilder_delete(builder);
            if rc != 0 || stream.is_null() {
                Err(rc)
            } else {
                Ok(stream)
            }
        }

        pub fn start(mixer: Arc<Mutex<AudioMixer>>) -> Option<Self> {
            unsafe {
                let ctx_ptr = Box::into_raw(Box::new(CallbackCtx {
                    mixer,
                    sample_rate: 48_000,
                }));

                // Prefer 48 kHz; if the device HAL rejects explicit rate, fall back to device native rate.
                let stream = match Self::try_open_stream(ctx_ptr, Some(48_000)) {
                    Ok(s) => s,
                    Err(rc1) => {
                        log::warn!("AAudio openStream(48kHz) failed (rc={rc1}), retrying with native rate");
                        match Self::try_open_stream(ctx_ptr, None) {
                            Ok(s) => s,
                            Err(rc2) => {
                                log::error!("AAudioStreamBuilder_openStream failed: rc={rc2}");
                                drop(Box::from_raw(ctx_ptr));
                                return None;
                            }
                        }
                    }
                };

                let sr = AAudioStream_getSampleRate(stream);
                if sr > 8000 {
                    (*ctx_ptr).sample_rate = sr as u32;
                }
                let burst = AAudioStream_getFramesPerBurst(stream).max(192);
                let cap = AAudioStream_getBufferCapacityInFrames(stream).max(burst);
                let desired = (burst * 4).clamp(1024, 4096).min(cap);
                let actual_buf = AAudioStream_setBufferSizeInFrames(stream, desired);
                let start_rc = AAudioStream_requestStart(stream);
                if start_rc != 0 {
                    log::error!("AAudioStream_requestStart failed: rc={start_rc}");
                    AAudioStream_close(stream);
                    drop(Box::from_raw(ctx_ptr));
                    return None;
                }

                log::info!(
                    "AAudio stereo output started at {} Hz (burst={}, buf={}/{})",
                    (*ctx_ptr).sample_rate,
                    burst,
                    actual_buf,
                    cap
                );
                Some(Self {
                    stream,
                    ctx_ptr,
                    paused: AtomicBool::new(false),
                })
            }
        }

        pub fn set_paused(&self, paused: bool) {
            if self.stream.is_null() {
                return;
            }
            let prev = self.paused.swap(paused, Ordering::AcqRel);
            if prev == paused {
                return;
            }
            unsafe {
                if paused {
                    let rc = AAudioStream_requestPause(self.stream);
                    if rc != 0 {
                        log::warn!("AAudioStream_requestPause rc={rc}");
                    }
                } else {
                    let rc = AAudioStream_requestStart(self.stream);
                    if rc != 0 {
                        log::warn!("AAudioStream_requestStart(resume) rc={rc}");
                    }
                }
            }
        }
    }

    impl Drop for AndroidAudioOutput {
        fn drop(&mut self) {
            unsafe {
                if !self.stream.is_null() {
                    AAudioStream_requestStop(self.stream);
                    AAudioStream_close(self.stream);
                    self.stream = ptr::null_mut();
                }
                if !self.ctx_ptr.is_null() {
                    drop(Box::from_raw(self.ctx_ptr));
                    self.ctx_ptr = ptr::null_mut();
                }
            }
        }
    }
}

#[cfg(target_os = "android")]
pub use imp::AndroidAudioOutput;
