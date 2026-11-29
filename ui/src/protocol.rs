//! Protocol payloads shared by this UI and `auuki-service`.
//!
//! The service owns every piece of authoritative state; this crate only mirrors it. The
//! shapes follow `MIGRATION_ANALYSIS.md` §1 (UI/service split) and §2 (the state machines
//! the service enforces).
//!
//! TODO(integration): move this module into a shared `auuki-protocol` crate as soon as
//! `auuki-service` lands in this workspace. Both sides must derive from one definition, so
//! nothing here may be edited to match the service after the fact; change the protocol first.
//!
//! Framing is not defined here. Length-prefixed JSON-RPC over a local socket (desktop),
//! bound-service messages (Android) and XPC (iOS) carry these payloads as JSON. Serde's
//! default externally tagged representation is used; the envelope belongs to the transport.

// Half of these shapes are written by the service, not by this crate: the app only reads
// events and builds commands, so rustc sees the event side as dead until the service crate
// lands beside it (the unit tests are its only in-repo producer today).
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

/// Monotonic per-service event number. Events arrive in order; a gap means the UI missed
/// something and must send [`UiCommand::Resync`] instead of guessing.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Seq(pub u64);

/// UI to service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiCommand {
    /// Subscribe. The service answers with [`ServiceEventBody::Snapshot`].
    Attach,
    /// Unsubscribe. The service forgets this client.
    Detach,
    /// Run a domain command. The service validates it against its own state and answers with
    /// the resulting events, or ignores it when the transition is illegal.
    SendCommand(SessionCommand),
    /// Replay every event with `seq > after`, starting with a fresh snapshot.
    Resync { after: Seq },
}

/// Service to UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiEvent {
    ServiceEvent(ServiceEvent),
    /// The service ended this subscription (another client attached, or it is shutting down).
    Detached,
}

/// One sequenced change. The only thing a subscribed UI receives besides [`UiEvent::Detached`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServiceEvent {
    pub seq: Seq,
    pub body: ServiceEventBody,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceEventBody {
    /// Authoritative state at [`ServiceEvent::seq`]: the answer to Attach, and the first event
    /// after a Resync.
    Snapshot(SessionSnapshot),
    Recording(RecordingState),
    Workout(WorkoutState),
    Device(DeviceState),
    Control(ControlState),
    /// The service's clock, sampled at 1 Hz while a recording runs. The UI never counts time.
    Tick {
        elapsed_s: f64,
    },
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

/// §2, "BLE device".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceState {
    pub status: DeviceStatus,
    /// The advertised name of the connected (or connecting) trainer.
    pub name: Option<String>,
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

/// §2, "Control mode". The mode follows the target the rider set, so it is derived rather
/// than stored beside it: a slope target and a power target cannot both be held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlState {
    pub target: Option<Target>,
}

impl ControlState {
    /// The active mode, or `None` while no target is set.
    pub fn mode(&self) -> Option<ControlMode> {
        self.target.as_ref().map(Target::mode)
    }
}

/// What the rider asked the trainer for. The variant is the mode (§2: slope outranks power).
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

/// Domain commands the UI may send. The service checks each against its current state and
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
    ConnectDevice,
    DisconnectDevice,
    SetTarget(Target),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_supplies_its_own_mode() {
        let control = ControlState {
            target: Some(Target::Sim { grade_pct: 4.5 }),
        };
        assert_eq!(control.mode(), Some(ControlMode::Sim));
        assert_eq!(ControlState::default().mode(), None);
        assert_eq!(
            Target::Resistance { level: 3 }.mode(),
            ControlMode::Resistance
        );
    }

    #[test]
    fn commands_round_trip_through_json() {
        let cmd = UiCommand::SendCommand(SessionCommand::SetTarget(Target::Erg { watts: 210 }));
        let json = serde_json::to_string(&cmd).unwrap();
        assert_eq!(serde_json::from_str::<UiCommand>(&json).unwrap(), cmd);
    }
}
