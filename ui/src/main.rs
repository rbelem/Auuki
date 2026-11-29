//! Desktop headless-capable entry point. The view and state live in the library
//! so the Android cdylib can use the same code.

use auuki_ui::{attached, desynced, paused, view, State};
use rune::AppSpec;

fn main() {
    rune::run(AppSpec::<State> {
        scenes: &[
            ("attached", attached),
            ("paused", paused),
            ("desynced", desynced),
        ],
        ..AppSpec::new("Auuki", (420.0, 560.0), State::default, view)
    });
}

