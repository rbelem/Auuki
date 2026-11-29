//! Native Android entry point for Auuki.
//!
//! The view and state come from the same library as the desktop app. Rune's
//! Kotlin host (RuneActivity/RuneView) owns the SurfaceView and drives this
//! cdylib over JNI; see Rune's dev/ANDROID.md at the pinned rev.

#![forbid(unsafe_code)]

use auuki_ui::{view, State};
use rune::{App, AppSpec};

pub fn start() {
    App::new(AppSpec::new("Auuki", (420.0, 900.0), State::default, view)).run();
}

rune::android_main!(start);
