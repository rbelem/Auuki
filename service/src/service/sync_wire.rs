//! The core's view of cloud sync: no I/O, only a queue and the last snapshot.
//!
//! The worker owns the network, the browser and the clock. This module translates a wire
//! command into a worker request and stores the snapshot the worker reports, so a client
//! that attaches starts from the current state. Kept out of `service.rs` because the
//! session core and the sync queue are different concerns.

use crate::rpc::{ServiceEventBody, SyncCommand, SyncSnapshot};
use crate::sync::runtime::{enqueue, Request};

use super::Core;

impl Core {
    /// Store and publish the sync state only when it changed. The worker reports after every
    /// request, including one that failed, so a no-op must not advance the sequence.
    pub(super) fn set_sync(&mut self, snapshot: SyncSnapshot) {
        if snapshot != self.sync_state {
            self.sync_state = snapshot.clone();
            self.publish(ServiceEventBody::Sync(snapshot));
        }
    }

    /// Forward a sync command to the worker. The core never blocks on the network.
    pub(super) fn apply_sync(&mut self, command: SyncCommand) {
        if self.sync.is_none() {
            eprintln!("sync: command ignored because this build has no sync worker");
            return;
        }
        match command {
            SyncCommand::Connect { service } => {
                self.request_sync(Request::Connect(service.into()));
            }
            SyncCommand::Disconnect { service } => {
                self.request_sync(Request::Disconnect(service.into()));
            }
            SyncCommand::StravaRedirect { code, state } => {
                self.request_sync(Request::StravaRedirect { code, state });
            }
            SyncCommand::RefreshPlanned => self.begin_planned_refresh(),
        }
    }

    /// Queue one worker request. A full queue means an upload is in flight and the request is
    /// dropped rather than stalling the ride clock. Without a worker there is nothing to do;
    /// a ride simply stops without an upload, which is the build's configuration.
    pub(super) fn request_sync(&self, request: Request) {
        if let Some(sender) = &self.sync {
            enqueue(sender, request);
        }
    }
}
