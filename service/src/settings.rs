//! Rider settings the service needs for derived numbers.
//!
//! The full settings document from ticket #34 does not exist yet, so this is the
//! seam it will fill. Until then a caller supplies FTP directly (the standalone
//! binary reads `AUUKI_FTP_WATTS`), and every FTP-relative value stays absent
//! rather than guessing a default.

/// Configuration that changes how ride numbers are derived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Functional threshold power in watts. `None` means the rider has not set it,
    /// so a target has no FTP-relative percentage and the FIT session has no
    /// threshold power.
    pub ftp_watts: Option<u16>,
}
