//! Platform adapters the sync shell needs but cannot own: the browser handoff and a real
//! clock.
//!
//! Opening a browser is a side effect no unit test can observe, so [opener_for] is a pure
//! function over the target OS and is tested, while [SystemBrowser] only spawns the chosen
//! command. The Strava redirect comes back through the loopback callback listener in
//! [crate::sync::callback], not through this module.

use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::sync::error::SyncError;
use crate::sync::shell::{Browser, Sleeper};

/// One command that opens a URL in the platform browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opener {
    program: &'static str,
    args: Vec<String>,
}

impl Opener {
    pub fn program(&self) -> &'static str {
        self.program
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// The browser command for a target OS. `None` means this build has no handoff for it.
///
/// Android's `am` command is available to any process in the app; the browser it starts
/// receives the same redirect URI the desktop flow uses.
pub fn opener_for(os: &str, url: &str) -> Option<Opener> {
    let opener = match os {
        "linux" => Opener {
            program: "xdg-open",
            args: vec![url.to_owned()],
        },
        "macos" => Opener {
            program: "open",
            args: vec![url.to_owned()],
        },
        // `start` treats its first quoted argument as a window title, hence the empty one.
        "windows" => Opener {
            program: "cmd",
            args: vec![
                "/C".to_owned(),
                "start".to_owned(),
                String::new(),
                url.to_owned(),
            ],
        },
        "android" => Opener {
            program: "am",
            args: vec![
                "start".to_owned(),
                "-a".to_owned(),
                "android.intent.action.VIEW".to_owned(),
                "-d".to_owned(),
                url.to_owned(),
            ],
        },
        _ => return None,
    };
    Some(opener)
}

/// Opens the authorization URL with the platform's URL handler.
///
/// The child is not waited for: the rider may take a minute in the browser, and the shell
/// must not hold its thread on that. A successful spawn is the strongest assertion available
/// without a display; the callback listener proves the return trip.
pub struct SystemBrowser;

impl Browser for SystemBrowser {
    fn open(&self, url: &str) -> Result<(), SyncError> {
        let os = std::env::consts::OS;
        let opener = opener_for(os, url).ok_or_else(|| SyncError::Configuration {
            message: format!("no browser handoff for {os}"),
        })?;
        Command::new(opener.program)
            .args(&opener.args)
            .spawn()
            .map(|_child| ())
            .map_err(|error| SyncError::Configuration {
                message: format!("open browser: {error}"),
            })
    }
}

/// Waits on the calling thread. Upload polling and rate-limit backoff run on the sync worker,
/// never on the core or the UI thread, so a real sleep is correct in production.
#[derive(Clone, Copy, Debug, Default)]
pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, seconds: u64) {
        thread::sleep(Duration::from_secs(seconds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_platform_passes_the_url_as_one_argument() {
        for os in ["linux", "macos"] {
            let opener = opener_for(os, "https://example.test/oauth").expect("opener");
            assert_eq!(opener.args(), ["https://example.test/oauth"]);
        }

        let android = opener_for("android", "https://example.test/oauth").expect("opener");
        assert_eq!(android.program(), "am");
        assert_eq!(
            android.args().last().map(String::as_str),
            Some("https://example.test/oauth")
        );

        let windows = opener_for("windows", "https://example.test/oauth").expect("opener");
        assert_eq!(windows.program(), "cmd");
        assert_eq!(
            windows.args().last().map(String::as_str),
            Some("https://example.test/oauth")
        );
    }

    #[test]
    fn an_unknown_platform_has_no_handoff() {
        assert_eq!(opener_for("plan9", "https://example.test/oauth"), None);
    }

    #[test]
    fn the_real_sleeper_accepts_a_zero_wait() {
        ThreadSleeper.sleep(0);
    }
}
