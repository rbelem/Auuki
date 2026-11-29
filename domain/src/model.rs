use serde::{Deserialize, Serialize};

/// A parsed workout: an ordered list of intervals plus its document metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workout {
    pub intervals: Vec<Interval>,
    pub meta: Meta,
}

/// Document metadata. Missing or empty ZWO elements fall back to the values in
/// [`Meta::default`], matching the browser parser.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub author: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub subcategory: String,
    pub sport_type: String,
    pub tags: String,
    /// Sum of all time-based interval durations, in seconds.
    pub duration_secs: f64,
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            author: "Unknown".into(),
            name: "Custom".into(),
            description: "Custom".into(),
            category: "Custom".into(),
            subcategory: String::new(),
            sport_type: "bike".into(),
            tags: String::new(),
            duration_secs: 0.0,
        }
    }
}

/// How long an interval or step lasts. The two units never mix inside one
/// interval, and the parser sets exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "unit", content = "value", rename_all = "snake_case")]
pub enum Duration {
    /// Seconds.
    Time(f64),
    /// Metres.
    Distance(f64),
}

impl Duration {
    pub fn time(self) -> Option<f64> {
        match self {
            Self::Time(secs) => Some(secs),
            Self::Distance(_) => None,
        }
    }

    pub fn distance(self) -> Option<f64> {
        match self {
            Self::Distance(meters) => Some(meters),
            Self::Time(_) => None,
        }
    }
}

/// One block of a workout. A ZWO `IntervalsT` becomes several intervals, one
/// per on and off effort.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Interval {
    pub duration: Duration,
    pub steps: Vec<Step>,
}

/// A step keeps its source element as its variant. The payload is identical
/// across variants; the variant is what the timeline and the UI branch on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Warmup(StepBody),
    Cooldown(StepBody),
    Interval(StepBody),
    Recovery(StepBody),
    Ramp(StepBody),
    Steady(StepBody),
}

impl Step {
    pub fn body(&self) -> &StepBody {
        match self {
            Self::Warmup(body)
            | Self::Cooldown(body)
            | Self::Interval(body)
            | Self::Recovery(body)
            | Self::Ramp(body)
            | Self::Steady(body) => body,
        }
    }

    pub fn body_mut(&mut self) -> &mut StepBody {
        match self {
            Self::Warmup(body)
            | Self::Cooldown(body)
            | Self::Interval(body)
            | Self::Recovery(body)
            | Self::Ramp(body)
            | Self::Steady(body) => body,
        }
    }

    pub fn kind(&self) -> StepKind {
        match self {
            Self::Warmup(_) => StepKind::Warmup,
            Self::Cooldown(_) => StepKind::Cooldown,
            Self::Interval(_) => StepKind::Interval,
            Self::Recovery(_) => StepKind::Recovery,
            Self::Ramp(_) => StepKind::Ramp,
            Self::Steady(_) => StepKind::Steady,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Warmup,
    Cooldown,
    Interval,
    Recovery,
    Ramp,
    Steady,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepBody {
    pub duration: Duration,
    pub target: Target,
    pub messages: Vec<TextEvent>,
}

/// What the trainer or simulation should hold for one step.
///
/// Variants are mutually exclusive, so a step cannot carry power *and* heart
/// rate, or a load target *and* nothing. Cadence rides inside the load variants
/// because it is set at the same time as the load; [`Target::Cadence`] covers
/// the ZWO case where cadence is the only attribute present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Power {
        power: PowerTarget,
        cadence: Option<CadenceTarget>,
    },
    Slope {
        slope: SlopeTarget,
        cadence: Option<CadenceTarget>,
    },
    PowerAndSlope {
        power: PowerTarget,
        slope: SlopeTarget,
        cadence: Option<CadenceTarget>,
    },
    Cadence(CadenceTarget),
    /// Reserved for HR-target workout formats. ZWO has no standard element.
    Hr(HrTarget),
    FreeRide,
}

/// Target power as a fraction of FTP. `0.85` means 85 percent of FTP.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct PowerTarget(f64);

impl PowerTarget {
    pub fn new(fraction_of_ftp: f64) -> Self {
        Self(fraction_of_ftp)
    }

    pub fn fraction(self) -> f64 {
        self.0
    }

    pub fn percent(self) -> f64 {
        self.0 * 100.0
    }
}

/// Target grade as a percentage. `2.0` means a two percent climb.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct SlopeTarget(f64);

impl SlopeTarget {
    pub fn new(percent: f64) -> Self {
        Self(percent)
    }

    pub fn percent(self) -> f64 {
        self.0
    }

    pub fn fraction(self) -> f64 {
        self.0 / 100.0
    }
}

/// Cadence in revolutions per minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CadenceTarget(u32);

impl CadenceTarget {
    pub fn new(rpm: u32) -> Self {
        Self(rpm)
    }

    pub fn rpm(self) -> u32 {
        self.0
    }
}

/// Heart rate in beats per minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HrTarget(u32);

impl HrTarget {
    pub fn new(bpm: u32) -> Self {
        Self(bpm)
    }

    pub fn bpm(self) -> u32 {
        self.0
    }
}

/// A coach message attached to a step. `offset` is seconds from the start of
/// that step, so playback never has to know the workout-global clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEvent {
    pub offset: f64,
    pub duration: Option<u32>,
    pub message: String,
}
