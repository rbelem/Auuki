//! Recording observer wiring for a host that mirrors the ride state.
//!
//! Android holds FLAG_KEEP_SCREEN_ON through this: the core reports open, pause and stop,
//! and the host flips a window flag. The observer runs on the core thread, so it may only
//! record a boolean and return.

use std::sync::Arc;

use crate::session::WatchStatus;

use super::Core;

/// A callback the host installs to mirror whether a ride is recording.
pub type RecordingObserver = Arc<dyn Fn(bool) + Send + Sync>;

impl Core {
    /// True while the rider's ride is open, including a pause: a pause is still a ride in
    /// progress and the screen must not sleep under it.
    pub(super) fn recording_active(&self) -> bool {
        self.session.watch_status != WatchStatus::Stopped
    }

    /// Tell the host's observer when the recording opens or closes.
    pub(super) fn notify_recording(&self) {
        if let Some(observer) = &self.recording_observer {
            observer(self.recording_active());
        }
    }

    /// Install the observer and report the state it would otherwise miss.
    pub(super) fn install_observer(&mut self, observer: RecordingObserver) {
        observer(self.recording_active());
        self.recording_observer = Some(observer);
    }
}
