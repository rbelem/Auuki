//! Desktop headless-capable entry point. The view and state live in the library
//! so the Android cdylib can use the same code.

use auuki_ui::{
    attached, desynced, home_scene, paused, settings_scene, view, workouts_scene, State,
};
use rune::AppSpec;

fn main() {
    rune::run(AppSpec::<State> {
        scenes: &[
            ("home", home_scene),
            ("settings", settings_scene),
            ("workouts", workouts_scene),
            ("attached", attached),
            ("paused", paused),
            ("desynced", desynced),
        ],
        ..AppSpec::new("Auuki", (420.0, 900.0), State::default, view)
    });
}
