//! The core loop entry points, split out of \`service.rs\` to stay under the 600-line
//! guardrail. They only construct a [Core] and pump its inbox.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use super::{Core, CoreMsg, Paths};
use crate::radio::Radios;
use crate::sync::runtime::{Link as SyncLink, Request as SyncRequest};

/// Run the core loop on the calling thread. Returns only if every sender is
/// gone, which means every thread feeding it has stopped.
/// This form persists the session and leaves the finished activity unwritten,
/// for callers that have no file to give it.
pub fn run_core(inbox: Receiver<CoreMsg>, state_path: Option<PathBuf>) {
    run_core_with(
        inbox,
        Paths {
            state: state_path,
            credentials: None,
            ..Paths::default()
        },
        None,
        None,
    )
}

/// Same as [`run_core`] with a trainer radio thread attached.
pub fn run_core_with_radio(
    inbox: Receiver<CoreMsg>,
    state_path: Option<PathBuf>,
    radio: Option<Radios>,
) {
    run_core_with(
        inbox,
        Paths {
            state: state_path,
            credentials: None,
            ..Paths::default()
        },
        radio,
        None,
    )
}

/// Run the core loop with both destinations: the session snapshot and the
/// finished activity.
///
/// `updates` is the sender for the same channel as `inbox`. When [`Paths::credentials`]
/// names a directory, the core also starts the production sync worker (TLS, protected files,
/// browser handoff) and feeds its state to that channel. The link lives for the whole loop,
/// so the callback listener and worker stop when the core exits.
pub fn run_core_with(
    inbox: Receiver<CoreMsg>,
    paths: Paths,
    radio: Option<Radios>,
    updates: Option<std::sync::mpsc::SyncSender<CoreMsg>>,
) {
    let link = match (&paths.credentials, updates) {
        (Some(dir), Some(updates)) => match crate::sync::runtime::spawn(dir.clone(), updates) {
            Ok(link) => Some(link),
            Err(error) => {
                eprintln!("sync: worker failed to start: {error}");
                None
            }
        },
        _ => None,
    };
    let sync = link.as_ref().map(SyncLink::sender);
    run_core_with_sync(inbox, paths, radio, sync);
}

/// The core loop with an injected sync queue. Production passes the link's sender; a test
/// passes a channel it can read to prove a finished ride asks for an upload.
pub fn run_core_with_sync(
    inbox: Receiver<CoreMsg>,
    paths: Paths,
    radio: Option<Radios>,
    sync: Option<std::sync::mpsc::SyncSender<SyncRequest>>,
) {
    let mut core = Core::new(paths, radio, sync);
    while let Ok(msg) = inbox.recv() {
        if matches!(msg, CoreMsg::Shutdown) {
            core.shutdown();
            break;
        }
        core.handle(msg);
    }
}
