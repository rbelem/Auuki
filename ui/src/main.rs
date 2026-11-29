//! Desktop entry point. The view, state and transport live in the library so the Android
//! cdylib runs the same app.

fn main() {
    rune::run(auuki_ui::app_spec());
}
