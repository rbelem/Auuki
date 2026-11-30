//! The app settings document: where it lives, how it is trusted, and what it drives.
//!
//! Settings sit beside the session snapshot, so one process directory holds both. A file that
//! cannot be decoded or validated is logged and ignored; the service still starts with the
//! documented defaults. A change from a client is merged and validated before it replaces the
//! current document, so an out-of-range patch never destroys a good one.

use std::path::{Path, PathBuf};

use auuki_domain::physics::{Model, ModelConfig};
use auuki_protocol::Settings;

use crate::session::Session;

const SETTINGS_FILE: &str = "settings.json";

/// The settings file that belongs to a session snapshot.
pub fn path_beside(state_path: &Path) -> PathBuf {
    state_path.with_file_name(SETTINGS_FILE)
}

/// Read a persisted document, or the defaults. Every failure mode is safe: a corrupt or
/// out-of-range file is logged and replaced by the defaults in memory, never by a panic.
pub fn load(path: &Path) -> Settings {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) => match settings.validate() {
                Ok(()) => settings,
                Err(error) => {
                    eprintln!("settings {}: {error}; using defaults", path.display());
                    Settings::default()
                }
            },
            Err(error) => {
                eprintln!("settings {}: {error}; using defaults", path.display());
                Settings::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            eprintln!("settings {}: {error}; using defaults", path.display());
            Settings::default()
        }
    }
}

/// Write a validated document atomically: temp file then rename.
pub fn persist(path: &Path, settings: &Settings) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    std::fs::rename(temp, path)
}

/// Push the two rider switches into the reducer's copy. They are the document's only fields
/// the session state machine reads directly.
pub fn apply_to_session(session: &mut Session, settings: &Settings) {
    session.auto_start_enabled = settings.auto_start;
    session.auto_pause_enabled = settings.auto_pause;
}

/// The resistance model with the rider's mass. A Sim target uses it to turn power into speed
/// when no speed sensor reports one.
pub fn physics_model(settings: &Settings) -> Model {
    Model::new(ModelConfig {
        mass: settings.weight_kg,
        ..ModelConfig::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use auuki_protocol::{SettingsPatch, Theme, Units};

    #[test]
    fn a_missing_file_is_the_documented_default() {
        let path = std::env::temp_dir().join("auuki-settings-missing-does-not-exist.json");
        assert_eq!(load(&path), Settings::default());
    }

    #[test]
    fn a_corrupt_file_is_ignored() {
        let path = std::env::temp_dir().join(format!(
            "auuki-settings-corrupt-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, "not a settings document").unwrap();
        assert_eq!(load(&path), Settings::default());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_document_round_trips_and_drives_the_session_flags() {
        let path = std::env::temp_dir().join(format!(
            "auuki-settings-roundtrip-{}.json",
            std::process::id()
        ));
        let settings = Settings {
            ftp_watts: 310,
            weight_kg: 82.5,
            units: Units::Imperial,
            theme: Theme::Light,
            volume: 0,
            auto_start: false,
            auto_pause: false,
            tiles: auuki_protocol::TileSelection {
                power: 1,
                heart_rate: 2,
                cadence: 3,
                target: 1,
                small_stat: 2,
            },
        };
        persist(&path, &settings).unwrap();
        assert_eq!(load(&path), settings);

        let mut session = Session::new();
        apply_to_session(&mut session, &settings);
        assert!(!session.auto_start_enabled);
        assert!(!session.auto_pause_enabled);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn mass_comes_from_the_document() {
        let settings = Settings {
            weight_kg: 61.0,
            ..Settings::default()
        };
        let model = physics_model(&settings);
        let expected = model
            .power_to_max_speed(auuki_domain::physics::PowerQuery {
                power: 200.0,
                ..Default::default()
            })
            .expect("a real root");
        let default = physics_model(&Settings::default())
            .power_to_max_speed(auuki_domain::physics::PowerQuery {
                power: 200.0,
                ..Default::default()
            })
            .expect("a real root");
        assert!(
            expected > default,
            "a lighter rider is faster for the same power"
        );
    }

    #[test]
    fn a_patch_only_touches_the_fields_it_names() {
        let base = Settings::default();
        let patch = SettingsPatch {
            ftp_watts: Some(260),
            ..SettingsPatch::default()
        };
        let next = patch.apply(&base);
        assert_eq!(next.ftp_watts, 260);
        assert_eq!(next.weight_kg, base.weight_kg);
        assert_eq!(next.units, base.units);
    }
}
