//! Typed RPC between the UI and the service.
//!
//! Wire format: a 4-byte big-endian length followed by that many bytes of JSON.
//! The payload is a [`Command`] from a client or a [`UiEvent`] from the service.
//! Length-prefixing keeps framing independent of JSON whitespace and lets a
//! reader reject an oversized frame before allocating it.
//!
//! The payload types live in `auuki-protocol`; this module owns only the framing
//! and re-exports the payloads so the service has one import path.

use std::io::{ErrorKind, Read, Write};

use serde::de::DeserializeOwned;
use serde::Serialize;

pub use auuki_protocol::{
    ActivityHistory, ActivitySummary, Command, ControlMode, ControlState, DeviceInfo,
    DeviceRejectReason, DeviceRole, DeviceSlot, DeviceState, DeviceStatus, DraftInterval,
    LapSummary, Metrics, PlanInterval, PlanMessage, PlanTarget, PlannedWorkout, PlannedWorkouts,
    RecordingState, RpcError, Seq, SeriesPoint, ServiceEvent, ServiceEventBody, SessionCommand,
    SessionSnapshot, Settings, SettingsError, SettingsPatch, SyncCommand, SyncSnapshot, Target,
    Theme, TileSelection, UiEvent, Units, WorkoutDraft, WorkoutLibrary, WorkoutMeta, WorkoutPlan,
    WorkoutState, WorkoutStepKind, WorkoutSummary, WorkoutTimeline,
};

/// Refuse frames larger than this. A session snapshot is a few hundred bytes;
/// anything near a megabyte is a bug or an attack.
pub const MAX_FRAME_LEN: u32 = 1 << 20;

/// Write one length-prefixed JSON frame and flush it.
pub fn write_frame<T: Serialize>(writer: &mut impl Write, value: &T) -> Result<(), RpcError> {
    let payload = serde_json::to_vec(value).map_err(|error| RpcError::MalformedJson {
        message: error.to_string(),
    })?;
    let len = u32::try_from(payload.len()).map_err(|_| RpcError::FrameTooLarge {
        len: u32::MAX,
        max: MAX_FRAME_LEN,
    })?;
    if len > MAX_FRAME_LEN {
        return Err(RpcError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }

    writer.write_all(&len.to_be_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

/// Read one length-prefixed JSON frame.
pub fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T, RpcError> {
    let mut len_bytes = [0u8; 4];
    read_exact(reader, &mut len_bytes)?;
    let len = u32::from_be_bytes(len_bytes);

    if len > MAX_FRAME_LEN {
        return Err(RpcError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }
    if len == 0 {
        return Err(RpcError::MalformedJson {
            message: "empty frame".to_string(),
        });
    }

    let mut payload = vec![0u8; len as usize];
    read_exact(reader, &mut payload)?;

    serde_json::from_slice(&payload).map_err(|error| RpcError::MalformedJson {
        message: error.to_string(),
    })
}

/// EOF anywhere inside a frame is a peer disconnect, not a protocol error.
fn read_exact(reader: &mut impl Read, buf: &mut [u8]) -> Result<(), RpcError> {
    match reader.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => Err(RpcError::Disconnected),
        Err(error) => Err(RpcError::Io {
            message: error.to_string(),
        }),
    }
}
