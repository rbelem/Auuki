//! Length-prefixed JSON transport to the session service.
//!
//! The wire format is the protocol crate's job to define and this module's job to carry: a
//! 4-byte big-endian length followed by that many bytes of JSON. The reader runs on its own
//! thread and wakes the UI through Rune's `Waker`, so a service tick repaints the view even
//! when nothing else changes.
//!
//! Failures are values, not panics. Every read or write path returns [`RpcError`], which the
//! state machine in `State::pump` turns into "detached, needs resync, retry later".

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use rune::Waker;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::protocol::{
    Command, RpcError, Seq, ServiceEvent, TOKEN_PATH_ENV, UI_TOKEN_PATH_ENV, UiEvent,
    default_token_path,
};

/// Refuse frames larger than this. The service uses the same limit.
pub const MAX_FRAME_LEN: u32 = 1 << 20;

/// Where the desktop service listens and where the Android app's service listens inside the
/// same app process. Keep in sync with `auuki-service`'s default port.
pub const SERVICE_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 41873);

/// A connection attempt that takes longer than this is treated as down, so the UI thread never
/// stalls on a wedged socket.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(250);

/// Read the loopback token the service wrote.
///
/// The UI's own variable wins, then the service's variable (the Android host sets one for the
/// whole process), then the default path. `None` means "not yet"; the caller reports
/// [`RpcError::Unauthorized`] and retries, so a service that has not started is not fatal.
pub fn read_token(port: u16) -> Option<String> {
    let path = std::env::var_os(UI_TOKEN_PATH_ENV)
        .or_else(|| std::env::var_os(TOKEN_PATH_ENV))
        .map(PathBuf::from)
        .unwrap_or_else(|| default_token_path(port));
    std::fs::read_to_string(path)
        .ok()
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty())
}

/// One message from the reader thread. These are transient frames delivered a few times
/// a second, not values held in a collection, so the size difference between a full event
/// and a failure is not worth an allocation per frame.
#[allow(clippy::large_enum_variant)]
pub enum Incoming {
    /// A decoded service event.
    Event(ServiceEvent),
    /// The service ended this subscription. The socket may still be open.
    Detached,
    /// The connection failed. The reader thread has stopped.
    Failed(RpcError),
}

/// The UI's half of the connection: a write socket and the reader thread's inbox.
pub struct Transport {
    out: TcpStream,
    incoming: Receiver<Incoming>,
    /// Set once the reader thread is gone, so `next` reports the failure exactly once.
    closed: bool,
}

impl Transport {
    /// Connect and start the reader thread. `wake` runs after every event so the UI redraws.
    pub fn connect(addr: SocketAddr, wake: Waker) -> Result<Self, RpcError> {
        let out = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(io)?;
        out.set_nodelay(true).map_err(io)?;
        let mut input = out.try_clone().map_err(io)?;
        let (tx, incoming) = mpsc::channel();

        thread::Builder::new()
            .name("auuki-ui-rpc".to_owned())
            .spawn(move || {
                loop {
                    match read_frame::<UiEvent>(&mut input) {
                        Ok(UiEvent::ServiceEvent(event)) => {
                            if tx.send(Incoming::Event(event)).is_err() {
                                return;
                            }
                            wake();
                        }
                        Ok(UiEvent::Detached) => {
                            // The service keeps the socket open, so keep reading: the client
                            // resyncs in place rather than reconnecting.
                            if tx.send(Incoming::Detached).is_err() {
                                return;
                            }
                            wake();
                        }
                        Err(error) => {
                            let _ = tx.send(Incoming::Failed(error));
                            return;
                        }
                    }
                }
            })
            .map_err(io)?;

        Ok(Self {
            out,
            incoming,
            closed: false,
        })
    }

    /// Queue one command. The caller owns framing and ordering; this writes immediately.
    pub fn send(&mut self, command: &Command) -> Result<(), RpcError> {
        write_frame(&mut self.out, command)
    }

    /// The next message, if the reader thread has one. Returns a single `Failed` when the
    /// thread exits, then `None` forever.
    pub fn poll(&mut self) -> Option<Incoming> {
        if self.closed {
            return None;
        }
        match self.incoming.try_recv() {
            Ok(message) => Some(message),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.closed = true;
                Some(Incoming::Failed(RpcError::Disconnected))
            }
        }
    }
}

impl Drop for Transport {
    /// Closing the write half is what tells the reader thread to stop. Without it a dropped
    /// transport leaves a thread blocked in `read` until the peer hangs up, and the retry loop
    /// would leak one thread per failed connection.
    fn drop(&mut self) {
        let _ = self.out.shutdown(Shutdown::Both);
    }
}

fn io(error: std::io::Error) -> RpcError {
    RpcError::Io {
        message: error.to_string(),
    }
}

/// Write one length-prefixed JSON frame and flush it.
fn write_frame<T: Serialize>(writer: &mut impl Write, value: &T) -> Result<(), RpcError> {
    let payload = serde_json::to_vec(value).map_err(|error| RpcError::MalformedJson {
        message: error.to_string(),
    })?;
    let Ok(len) = u32::try_from(payload.len()) else {
        return Err(RpcError::FrameTooLarge {
            len: u32::MAX,
            max: MAX_FRAME_LEN,
        });
    };
    if len > MAX_FRAME_LEN {
        return Err(RpcError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }
    writer.write_all(&len.to_be_bytes()).map_err(io)?;
    writer.write_all(&payload).map_err(io)?;
    writer.flush().map_err(io)
}

/// Read one length-prefixed JSON frame.
fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T, RpcError> {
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
            message: "empty frame".to_owned(),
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
        Err(error) => Err(io(error)),
    }
}

/// A resync request. The sequence is a hint; the service answers with a full snapshot either
/// way.
pub(crate) fn resync_command(last: Option<Seq>) -> Command {
    Command::Resync {
        after: last.unwrap_or_default(),
    }
}
