//! Native Android entry point for Auuki.
//!
//! The view and state come from the same library as the desktop app. Rune's
//! Kotlin host (RuneActivity/RuneView) owns the SurfaceView and drives this
//! cdylib over JNI; see Rune's dev/ANDROID.md at the pinned rev.
//!
//! The same cdylib also hosts the persistent session service. `dev.rune.AuukiService`
//! loads it, calls `nativeStart`, and the service core runs on its own threads while the
//! view comes and goes.

// JNI is the only unsafe surface, and it lives in `jni` below: two thin forwarders.
#![deny(unsafe_code)]

pub mod service;

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
mod jni {
    //! Name-resolved JNI entry points for `dev.rune.AuukiService`.
    //!
    //! `rune::android_main!` would export `JNI_OnLoad`, but it only registers Rune's view
    //! natives. This module exports the one loader and chains into Rune's, then leaves the two
    //! service methods to JNI name mangling, so no second `RegisterNatives` pass is needed.

    use std::ffi::c_void;

    #[unsafe(no_mangle)]
    pub extern "system" fn JNI_OnLoad(vm: *mut c_void, _reserved: *mut c_void) -> i32 {
        // SAFETY: ART passes the live JavaVM for the library being loaded. Seed Droidplug
        // before Rune's loader so every later BLE call, including from radio threads, can
        // reach the Android stack.
        unsafe {
            let java_vm = jni::JavaVM::from_raw(vm as *mut jni::sys::JavaVM);
            let status: Result<(), jni::errors::Error> = java_vm.attach_current_thread(|env| {
                if let Err(error) = btleplug::platform::init(env) {
                    eprintln!("auuki: BLE init failed: {error:?}");
                }
                Ok(())
            });
            if let Err(error) = status {
                eprintln!("auuki: BLE attach failed: {error:?}");
            }
        }
        // SAFETY: the same JavaVM pointer is still valid for Rune's loader.
        unsafe { rune::__android::jni_on_load(vm, crate::start) }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_rune_AuukiService_nativeStart(
        _env: *mut c_void,
        _this: *mut c_void,
    ) -> i32 {
        match crate::service::start(crate::service::DEFAULT_ADDR) {
            Ok(_) => 1,
            Err(error) => {
                eprintln!("auuki: service start failed: {error}");
                0
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_rune_AuukiService_nativeStop(
        _env: *mut c_void,
        _this: *mut c_void,
    ) {
        crate::service::stop();
    }

    /// The Kotlin activity polls this to hold FLAG_KEEP_SCREEN_ON while a ride records.
    /// It only reads an atomic, so it is safe to call every second on the UI thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_rune_AuukiWake_nativeRecordingActive(
        _env: *mut c_void,
        _this: *mut c_void,
    ) -> u8 {
        u8::from(crate::service::recording_active())
    }
}

use rune::App;

pub fn start() {
    App::new(auuki_ui::app_spec()).run();
}
