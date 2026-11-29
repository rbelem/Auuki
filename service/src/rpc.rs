//! Typed RPC between the UI and the service.
//!
//! Wire format: a 4-byte big-endian length followed by that many bytes of JSON.
//! The payload is a Command from the UI or a ServiceEvent from the service.
//! Length-prefixing keeps framing independent of JSON whitespace and lets a
//! reader reject an oversized frame before allocating it.

use std::error::Error;
use std::fmt;
use std::io::{ErrorKind, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::session::{Event, Session};

/// Refuse frames larger than this. A session snapshot is a few hundred bytes;
/// anything near a megabyte is a bug or an attack.
pub const MAX_FRAME_LEN: u32 = 1 << 20;

/// UI to service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Subscribe to updates and receive the current snapshot.
    Attach,
    /// Stop receiving updates. The service keeps running and keeps its state.
    Detach,
    /// Apply a domain event. Rejected unless the connection is attached.
    SendCommand { event: Event },
    /// Re-subscribe and receive the current snapshot, catching up after a gap.
    Resync,
}

/// Service to UI. Every frame is one of these.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceEvent {
    /// Authoritative state at attach or resync time.
    Snapshot { version: u64, session: Session },
    /// State after an applied command.
    SessionChanged { version: u64, session: Session },
    /// The 1-second clock fired. Sent only to attached clients.
    Heartbeat { version: u64, tick: u64 },
    /// A request failed. The connection stays usable.
    Error { error: RpcError },
}

/// Failure modes of the RPC layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RpcError {
    /// The peer closed the connection, possibly mid-frame.
    Disconnected,
    /// A socket read or write failed.
    Io { message: String },
    /// The length prefix exceeded MAX_FRAME_LEN.
    FrameTooLarge { len: u32, max: u32 },
    /// The payload was empty or not valid JSON for the expected type.
    MalformedJson { message: String },
    /// A command arrived on a connection that never attached.
    NotAttached,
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
