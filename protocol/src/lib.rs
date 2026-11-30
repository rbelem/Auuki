//! The Auuki wire protocol, defined once for the service and the UI.
//!
//! The service owns every piece of authoritative state; a client only mirrors it and sends
//! commands. Both sides derive their types from this crate, so a payload changes in one
//! place. Change the protocol here, never edit a copy in a caller.
//!
//! Framing is not defined here. A 4-byte big-endian length prefix plus JSON (see
//! `auuki_service::rpc`), a platform runtime's message channel, or XPC all carry these
//! payloads as JSON. Serde's default externally tagged representation is used; the envelope
//! belongs to the transport.
//!
//! Wire names are snake_case. [`Seq`] is a monotonic per-service event number: events arrive
//! in order, and a gap means the client missed one and must resync rather than guess.
//!
//! A connection is authenticated before it carries any other payload: the first frame must be
//! [`Command::Auth`] with the service's per-process token. The token file lives at
//! [`default_token_path`] unless [`TOKEN_PATH_ENV`] names another location.

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub mod activity;
pub mod planned;
pub mod series;
pub mod settings;
pub mod sync;
pub mod workout;

pub use settings::{
    FTP_MAX_WATTS, Settings, SettingsError, SettingsPatch, Theme, TileSelection, Units,
    WEIGHT_MAX_KG, WEIGHT_MIN_KG,
};

// Additive re-exports for the cloud-sync slice. No existing wire name changes.
pub use sync::{
    DownloadedActivity, ServiceSync, SyncAuthState, SyncCommand, SyncService, SyncSnapshot,
    SyncUploadState,
};

// Additive re-exports for the activity-history and planned-workout slices.
pub use activity::{ActivityHistory, ActivitySummary, POWER_ZONE_COUNT};
pub use planned::{PlannedWorkout, PlannedWorkouts};

// Additive re-exports for the workout slice. No existing wire name changes.
pub use workout::{
    DraftInterval, PlanInterval, PlanMessage, PlanTarget, WorkoutDraft, WorkoutLibrary,
    WorkoutMeta, WorkoutPlan, WorkoutStepKind, WorkoutSummary, WorkoutTimeline,
};

pub use series::{LIVE_SERIES_LEN, SeriesPoint};

/// Environment variable that names the token file. The service writes it; the UI reads it.
/// On Android the host sets it to the app's private files directory before the library starts.
pub const TOKEN_PATH_ENV: &str = "AUUKI_TOKEN_PATH";

/// Environment variable that overrides the UI's token path only. Useful when the UI and the
/// service are separate processes with different environments.
pub const UI_TOKEN_PATH_ENV: &str = "AUUKI_RPC_TOKEN_PATH";

/// The token file both sides use when no environment variable is set.
///
/// The name carries the listening port, so a service on another port does not overwrite this
/// one's secret. `XDG_RUNTIME_DIR` is a per-user, 0700 directory, which keeps the token out of
/// a shared `/tmp`. Without it the system temp directory is used; the token file itself is
/// created 0600, so another user still cannot read it.
pub fn default_token_path(port: u16) -> std::path::PathBuf {
    let name = format!("auuki-rpc-{port}.token");
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => std::path::PathBuf::from(dir).join(name),
        None => std::env::temp_dir().join(name),
    }
}

/// Monotonic per-service event number. Events arrive in order; a gap means the client missed
/// something and must send [`Command::Resync`] instead of guessing.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Seq(pub u64);

/// Client to service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    /// Prove this client is the app's own UI. Must be the first frame on every connection;
    /// the service closes a connection whose first frame is anything else.
    Auth { token: String },
    /// Subscribe. The service answers with a [`ServiceEventBody::Snapshot`]. Only valid after
    /// [`Command::Auth`].
    Attach,
    /// Unsubscribe. The service forgets this client and keeps its state.
    Detach,
    /// Run a domain command. The service validates it against its own state and answers with
    /// the resulting events, or ignores it when the transition is illegal.
    SendCommand(SessionCommand),
    /// Run a cloud-sync command. The sync slice answers with `ServiceEventBody::Sync` once
    /// the service state changes.
    Sync(SyncCommand),
    /// Catch up after a gap. `after` is the client's last sequence; the service
    /// reports a gap in its log and answers with a fresh snapshot at the head of
    /// the stream, so the client converges without an event log.
    Resync { after: Seq },
}

/// The UI's name for [`Command`], kept for the existing callers and tests.
pub use Command as UiCommand;

/// Service to client. Every frame is one of these.
///
/// These are transient wire messages sent a few times a second, not values held
/// in a collection, so the size difference between a full event and `Detached`
/// is not worth an extra allocation per frame.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiEvent {
    /// One sequenced change.
    ServiceEvent(ServiceEvent),
    /// The service ended this subscription (another client attached, or it is shutting down).
    Detached,
}

/// One sequenced change. The only thing a subscribed client receives besides
/// [`UiEvent::Detached`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServiceEvent {
    pub seq: Seq,
    pub body: ServiceEventBody,
}

// A snapshot carries the whole session while a tick carries a number. Both are
// short-lived frames, so the same reasoning as `UiEvent` applies.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceEventBody {
    /// Authoritative state at [`ServiceEvent::seq`]: the answer to Attach, and the first event
    /// after a Resync.
    Snapshot(SessionSnapshot),
    Recording(RecordingState),
    Workout(WorkoutState),
    Device(DeviceState),
    /// A connect request the service refused before it published a slot. Typed,
    /// so a client can show why instead of watching a row vanish.
    DeviceRejected {
        id: String,
        role: DeviceRole,
        reason: DeviceRejectReason,
    },
    Control(ControlState),
    /// The service's clock, sampled at 1 Hz while a recording runs. The client never counts
    /// time.
    Tick {
        elapsed_s: f64,
    },
    /// The latest live ride metrics, as one coherent sample.
    Metrics(Metrics),
    /// A lap closed by the rider or a controller. Carries the index and summary so
    /// a view can announce it without waiting for the next snapshot.
    Lap(LapSummary),
    /// The trainer refused a control write. The rider can see it instead of the
    /// command vanishing.
    Error {
        message: String,
    },
    /// The loaded course after a load, clear or progress change.
    Course(CourseState),
    /// What the adapter saw on the last scan. An empty list is a real answer.
    Devices(Vec<DeviceInfo>),
    /// The app settings document after a validated change.
    Settings(Settings),
    /// The cloud-sync state of both services. Sent whole, so a view cannot show a
    /// half-updated pair.
    Sync(SyncSnapshot),
    /// The workout library after a load, a selection or an import. Sent whole, so a
    /// view never renders a half-updated list.
    Workouts(WorkoutLibrary),
    /// The interval clock and coach text of the workout being ridden. Sent on start,
    /// on every interval boundary, on a text change and once per started second.
    WorkoutTimeline(WorkoutTimeline),
    /// The planned workouts from the rider's Intervals.icu calendar. Sent whole, so a
    /// view cannot show a half-updated list.
    Planned(PlannedWorkouts),
    /// The recorded-ride history after a stop, a delete, or a load. Sent whole.
    Activities(ActivityHistory),
}

/// One live ride sample. Each field is optional because a trainer, meter, or speed sensor may
/// be absent, and a sensor that never reported has no value to show. `elapsed_s` is the
/// service's clock at the sample, never a client count.
///
/// Units are in the field names. The service converts from sensor units (m/s, m) once, so a
/// view only formats for display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub power_watts: Option<i32>,
    pub cadence_rpm: Option<u32>,
    pub speed_kph: Option<f64>,
    pub heart_rate_bpm: Option<u32>,
    /// Moxy muscle oxygen, percent.
    pub smo2_percent: Option<f64>,
    /// Moxy total haemoglobin, g/dl.
    pub total_hemoglobin_gdl: Option<f64>,
    /// CORE body temperature, Celsius.
    pub core_temp_c: Option<f64>,
    /// CORE skin temperature, Celsius, when the frame carried it.
    pub skin_temp_c: Option<f64>,
    pub distance_km: Option<f64>,
    pub slope_pct: Option<f64>,
    pub elapsed_s: f64,
    /// Mean of the last three power samples.
    pub power_3s_watts: Option<i32>,
    /// Mean and maximum power over the open lap.
    pub power_lap_avg_watts: Option<i32>,
    pub power_avg_watts: Option<i32>,
    pub power_max_watts: Option<i32>,
    /// Lap and recording-wide heart rate.
    pub heart_rate_lap_avg_bpm: Option<u32>,
    pub heart_rate_avg_bpm: Option<u32>,
    pub heart_rate_max_bpm: Option<u32>,
    /// Lap and recording-wide cadence.
    pub cadence_lap_avg_rpm: Option<u32>,
    pub cadence_avg_rpm: Option<u32>,
    pub cadence_max_rpm: Option<u32>,
    /// Seconds in the current workout interval.
    pub interval_s: f64,
    /// Energy from power and moving time, the same value the FIT session writes.
    pub energy_kcal: Option<f64>,
    /// The OBC-reported virtual gear, only while a gear target is active.
    pub gear: Option<u8>,
    /// The active ERG target as a percentage of FTP, absent until FTP is set.
    pub target_ftp_percent: Option<f64>,
}

/// A closed lap, with the numbers a view and a FIT consumer share.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LapSummary {
    /// Zero-based index of the lap in this recording.
    pub index: u16,
    /// Moving seconds in the lap.
    pub elapsed_s: f64,
    pub power_avg_watts: Option<i32>,
    pub power_max_watts: Option<i32>,
    pub heart_rate_avg_bpm: Option<u32>,
    pub heart_rate_max_bpm: Option<u32>,
    pub cadence_avg_rpm: Option<u32>,
    pub cadence_max_rpm: Option<u32>,
}

/// The loaded course, as the view shows it. The route itself stays in the
/// service; a client only needs its name, length and where the rider is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CourseState {
    pub name: Option<String>,
    /// Total route length in metres.
    pub distance_m: Option<f64>,
    /// Metres travelled along the route.
    pub progress_m: Option<f64>,
    /// The grade the course currently commands.
    pub grade_pct: Option<f32>,
    /// True while the course still overrides the rider's target.
    pub active: bool,
}

/// Everything the view draws. Only the service writes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub device: DeviceState,
    pub recording: RecordingState,
    pub workout: WorkoutState,
    pub control: ControlState,
    /// Seconds elapsed in the current recording, counted by the service.
    pub elapsed_s: f64,
    /// The last metrics sample, or `None` before the service has one.
    pub metrics: Option<Metrics>,
    /// The finished FIT file from the last stopped ride, when the service wrote one.
    /// The path is private to the app: a client copies the bytes to an export target
    /// and never displays or logs it.
    #[serde(default)]
    pub activity: Option<PathBuf>,
    /// The persisted app settings. Always present so a client has a full document to render.
    #[serde(default)]
    pub settings: Settings,
    /// Every lap closed in the open recording, so a reattach recovers them.
    #[serde(default)]
    pub laps: Vec<LapSummary>,
    /// The loaded course, or the default when none is loaded.
    #[serde(default)]
    pub course: CourseState,
    /// The workout library and its selection. Empty when the directory has no files.
    #[serde(default)]
    pub workouts: WorkoutLibrary,
    /// The interval clock of the workout being ridden, when one is.
    #[serde(default)]
    pub timeline: Option<WorkoutTimeline>,
    /// The last LIVE_SERIES_LEN one-second graph points, oldest first. A reattach draws
    /// immediately from this; a live client appends as samples arrive.
    #[serde(default)]
    pub series: Vec<SeriesPoint>,
    /// Recorded rides, newest first, with the summary and report data the list and the
    /// RIDE REPORT tab draw.
    #[serde(default)]
    pub history: ActivityHistory,
    /// The planned workouts around today, with the one selected event.
    #[serde(default)]
    pub planned: PlannedWorkouts,
}

/// `MIGRATION_ANALYSIS.md` §2, "Recording".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    #[default]
    Stopped,
    Started,
    Paused,
}

/// §2, "Workout": `Done` while recording is legal; a new workout starts only from `Done`
/// once the interval index is past zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkoutState {
    #[default]
    Stopped,
    Started,
    Done,
}

/// What a sensor is for. Mirrors the PWA's `src/ble/enums.js` device types so a scan result
/// lands in the right slot and a metric can be resolved by the PWA's priority. A role comes
/// from advertised GATT services, never from the name: the Zwift Hub advertises heart rate but
/// is still a controllable trainer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceRole {
    Controllable,
    SpeedCadence,
    PowerMeter,
    #[default]
    HeartRate,
    SmO2,
    CoreTemp,
    OpenBikeControl,
    RaceController,
    Generic,
}

impl DeviceRole {
    /// Short label for a connection switch or a device card.
    pub fn label(self) -> &'static str {
        match self {
            Self::Controllable => "CONTROLLABLE",
            Self::SpeedCadence => "SPEED AND CADENCE",
            Self::PowerMeter => "POWER METER",
            Self::HeartRate => "HRM",
            Self::SmO2 => "MOXY",
            Self::CoreTemp => "CORE TEMP",
            Self::OpenBikeControl => "OPEN BIKE",
            Self::RaceController => "RACE CONTROLLER",
            Self::Generic => "SENSOR",
        }
    }
}

/// §2, "BLE device".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceState {
    /// The controllable trainer's status, kept for the original Home switch.
    pub status: DeviceStatus,
    /// The advertised name of the connected (or connecting) trainer.
    pub name: Option<String>,
    /// Every live link, one per role. Several roles can be connected at once.
    #[serde(default)]
    pub devices: Vec<DeviceSlot>,
}

/// One live BLE link. `id` is the platform handle (a BlueZ address, an Android MAC, a
/// CoreBluetooth UUID) and is opaque to clients: only the service passes it back to the
/// adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSlot {
    pub id: String,
    pub role: DeviceRole,
    pub status: DeviceStatus,
    pub name: Option<String>,
}

/// One device the service's adapter listed. The role comes from advertised services, not
/// from the name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub role: DeviceRole,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
}

/// Why the service refused a device connect request. A role without a codec is
/// discoverable and labelable but cannot carry a measurement, so linking it
/// would only produce a slot that always fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceRejectReason {
    /// This build has no measurement codec for the role.
    NoCodec,
}

/// §2, "Control mode". The mode follows the target the rider set, so it is derived rather
/// than stored beside it: a slope target and a power target cannot both be held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlState {
    pub target: Option<Target>,
    /// While true, the rider has locked mode selection. A target in the already
    /// active mode may still change; switching ERG/RESISTANCE/SLOPE cannot.
    #[serde(default)]
    pub locked: bool,
}

impl ControlState {
    /// The active mode, or `None` while no target is set.
    pub fn mode(&self) -> Option<ControlMode> {
        self.target.as_ref().map(Target::mode)
    }
}

/// What the rider asked the trainer for. The variant is the mode (§2: slope outranks power),
/// so one target carries exactly one mode and illegal combinations are unrepresentable.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Erg { watts: u16 },
    Sim { grade_pct: f32 },
    Resistance { level: u8 },
    VirtualGear { gear: u8 },
}

impl Target {
    pub fn mode(&self) -> ControlMode {
        match self {
            Target::Erg { .. } => ControlMode::Erg,
            Target::Sim { .. } => ControlMode::Sim,
            Target::Resistance { .. } => ControlMode::Resistance,
            Target::VirtualGear { .. } => ControlMode::VirtualGear,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    Erg,
    Sim,
    Resistance,
    VirtualGear,
}

/// Domain commands a client may send. The service checks each against its current state and
/// ignores illegal transitions (§2 "forbidden combinations").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionCommand {
    StartRecording,
    PauseRecording,
    ResumeRecording,
    StopRecording,
    StartWorkout,
    FinishWorkout,
    /// Mark a lap in the open recording. Ignored when no recording is open.
    Lap,
    /// Move the interval clock back one interval and re-apply its target.
    PreviousInterval,
    /// Skip to the next interval, or finish the workout after the last one.
    NextInterval,
    /// Select a library workout by id. The selection survives an attach.
    SelectWorkout {
        id: String,
    },
    /// Select one planned workout and load its structured steps into the library as the
    /// active workout. A planned event with no steps is rejected.
    SelectPlanned {
        id: String,
    },
    /// Delete a recorded ride: its FIT file and its history summary.
    DeleteActivity {
        id: String,
    },
    /// Bring a ZWO document onto the device. The service parses it before it
    /// writes anything, so a malformed document changes no library entry.
    LoadWorkout {
        name: String,
        contents: String,
    },
    /// Create or replace a workout from the editor's draft.
    SaveWorkout(WorkoutDraft),
    /// Connect to the first trainer the adapter lists. Kept for the one-trainer setup; a
    /// chooser sends `ScanDevices` then `ConnectDeviceById`.
    ConnectDevice,
    /// Connect to one trainer from the last `Devices` event.
    ConnectDeviceById(String),
    DisconnectDevice,
    /// Connect to a listed device as a specific role. Several roles stay connected at once.
    ConnectDeviceWithRole {
        id: String,
        role: DeviceRole,
    },
    /// Drop one live link by id, leaving the others alone.
    DisconnectDeviceById(String),
    /// Ask the adapter what it sees. The answer is `ServiceEventBody::Devices`.
    ScanDevices,
    SetTarget(Target),
    /// Change the settings document. The service merges, validates and then publishes it;
    /// an out-of-range patch is dropped and the previous document stays in force.
    UpdateSettings(SettingsPatch),
    /// Lock or unlock mode selection. The desired state is sent, so a retry is
    /// idempotent and cannot toggle the lock back.
    SetControlLock {
        locked: bool,
    },
    /// Load a FIT course. The service decodes it, owns the route and drives the
    /// slope from distance; the client only supplies the file bytes. A file with
    /// no distance or no altitude is rejected with an `Error` event.
    LoadCourse {
        bytes: Vec<u8>,
    },
    /// Drop the loaded course and restore the target that was active before it.
    ClearCourse,
}

/// Failure modes of the RPC layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RpcError {
    /// The peer closed the connection, possibly mid-frame.
    Disconnected,
    /// A socket read or write failed.
    Io { message: String },
    /// The length prefix exceeded the transport's frame limit.
    FrameTooLarge { len: u32, max: u32 },
    /// The payload was empty or not valid JSON for the expected type.
    MalformedJson { message: String },
    /// A command arrived on a connection that never attached.
    NotAttached,
    /// The first frame was not a valid [`Command::Auth`] for this process.
    Unauthorized,
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RpcError::Disconnected => write!(f, "peer disconnected"),
            RpcError::Io { message } => write!(f, "io error: {message}"),
            RpcError::FrameTooLarge { len, max } => {
                write!(f, "frame of {len} bytes exceeds the {max} byte limit")
            }
            RpcError::MalformedJson { message } => write!(f, "malformed frame: {message}"),
            RpcError::NotAttached => write!(f, "command received before attach"),
            RpcError::Unauthorized => write!(f, "connection did not authenticate"),
        }
    }
}

impl Error for RpcError {}

impl From<std::io::Error> for RpcError {
    fn from(error: std::io::Error) -> Self {
        RpcError::Io {
            message: error.to_string(),
        }
    }
}
