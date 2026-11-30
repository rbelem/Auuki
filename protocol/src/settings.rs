//! The app settings document and the partial updates a client sends for it.

use std::error::Error;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The unit system the rider chose. Values are stored in metric; this only changes display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Metric,
    Imperial,
}

impl Units {
    pub fn label(self) -> &'static str {
        match self {
            Self::Metric => "METRIC",
            Self::Imperial => "IMPERIAL",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Metric => Self::Imperial,
            Self::Imperial => Self::Metric,
        }
    }
}

/// The rider-facing theme. The stored value survives a restart even while a platform has only
/// one palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "DARK",
            Self::Light => "LIGHT",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// The chosen Home data tiles: one index per z-stack. The UI owns the labels, the service only
/// keeps the rider's selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileSelection {
    /// POWER_STACK index (0 = POWER, 1 = POWER 3S).
    pub power: u8,
    /// HEART_RATE_STACK index.
    pub heart_rate: u8,
    /// CADENCE_STACK index.
    pub cadence: u8,
    /// TARGET_STACK index (0 = TARGET, 1 = TARGET FTP).
    pub target: u8,
    /// SMALL_STATS index.
    pub small_stat: u8,
}

impl TileSelection {
    pub fn validate(self) -> Result<(), SettingsError> {
        if self.power >= 2
            || self.heart_rate >= 4
            || self.cadence >= 4
            || self.target >= 2
            || self.small_stat >= 4
        {
            return Err(SettingsError::TileOutOfRange);
        }
        Ok(())
    }
}

/// The one settings document the service owns. Values are metric; the unit choice is display.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub ftp_watts: u16,
    pub weight_kg: f64,
    pub units: Units,
    pub theme: Theme,
    /// 0 is muted, 100 is full volume.
    pub volume: u8,
    pub auto_start: bool,
    pub auto_pause: bool,
    pub tiles: TileSelection,
}

pub const FTP_MAX_WATTS: u16 = 2000;
pub const WEIGHT_MIN_KG: f64 = 20.0;
pub const WEIGHT_MAX_KG: f64 = 300.0;

impl Default for Settings {
    fn default() -> Self {
        Self {
            ftp_watts: 200,
            weight_kg: 75.0,
            units: Units::Metric,
            theme: Theme::Dark,
            volume: 50,
            auto_start: true,
            auto_pause: true,
            tiles: TileSelection::default(),
        }
    }
}

impl Settings {
    /// Reject a document the rider could not have meant. The service calls this before it
    /// replaces the previous document, so a bad patch is dropped whole.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.ftp_watts > FTP_MAX_WATTS {
            return Err(SettingsError::FtpOutOfRange {
                value: self.ftp_watts,
            });
        }
        if !self.weight_kg.is_finite()
            || self.weight_kg < WEIGHT_MIN_KG
            || self.weight_kg > WEIGHT_MAX_KG
        {
            return Err(SettingsError::WeightOutOfRange {
                value: self.weight_kg,
            });
        }
        if self.volume > 100 {
            return Err(SettingsError::VolumeOutOfRange { value: self.volume });
        }
        self.tiles.validate()
    }
}

/// A partial settings update. Every rider control changes one field, so a patch names only
/// what moved; the service merges it over the document it already validated.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ftp_watts: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<Units>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_start: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_pause: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiles: Option<TileSelection>,
}

impl SettingsPatch {
    pub fn apply(&self, base: &Settings) -> Settings {
        let mut next = base.clone();
        if let Some(value) = self.ftp_watts {
            next.ftp_watts = value;
        }
        if let Some(value) = self.weight_kg {
            next.weight_kg = value;
        }
        if let Some(value) = self.units {
            next.units = value;
        }
        if let Some(value) = self.theme {
            next.theme = value;
        }
        if let Some(value) = self.volume {
            next.volume = value;
        }
        if let Some(value) = self.auto_start {
            next.auto_start = value;
        }
        if let Some(value) = self.auto_pause {
            next.auto_pause = value;
        }
        if let Some(value) = self.tiles {
            next.tiles = value;
        }
        next
    }

    /// True when this patch asks for no change at all.
    pub fn is_empty(&self) -> bool {
        self == &SettingsPatch::default()
    }
}

/// Why a settings document was refused.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettingsError {
    FtpOutOfRange { value: u16 },
    WeightOutOfRange { value: f64 },
    VolumeOutOfRange { value: u8 },
    TileOutOfRange,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsError::FtpOutOfRange { value } => {
                write!(f, "FTP {value} W is outside 0..={FTP_MAX_WATTS}")
            }
            SettingsError::WeightOutOfRange { value } => write!(
                f,
                "weight {value} kg is outside {WEIGHT_MIN_KG}..={WEIGHT_MAX_KG}"
            ),
            SettingsError::VolumeOutOfRange { value } => {
                write!(f, "volume {value} is outside 0..=100")
            }
            SettingsError::TileOutOfRange => write!(f, "a selected data tile does not exist"),
        }
    }
}

impl Error for SettingsError {}
