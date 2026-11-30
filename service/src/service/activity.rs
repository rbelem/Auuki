//! Finished-ride files: the unique FIT, the history summary, and deleting a ride.
//!
//! A core with an activity directory keeps every ride under its own file and appends the
//! summary to the index. A core with only a `fit` path keeps the legacy single-file
//! behaviour, so callers that name one destination are unaffected.

use std::path::Path;

use auuki_fit as fit;

use crate::history;
use crate::rpc::ServiceEventBody;
use crate::sync::runtime::Request as SyncRequest;

use super::Core;

impl Core {
    /// Encode the finished activity and land it atomically, like persist().
    /// The path is optional, so a core with no destination still records.
    ///
    /// The path is private to the app, so the failure branch never logs it: a
    /// log line can outlive the process, and the rider cannot act on a path.
    pub(super) fn write_fit(&mut self, activity: fit::Activity) {
        // A failed stop must not leave the previous activity looking finished.
        self.activity = None;
        if let Some(dir) = self.activity_dir.clone() {
            self.write_history(activity, &dir);
            return;
        }
        let Some(path) = self.fit_path.clone() else {
            return;
        };
        let temp = path.with_extension("tmp");
        match std::fs::write(&temp, activity.encode()).and_then(|_| std::fs::rename(&temp, &path)) {
            Ok(()) => {
                self.activity = Some(path.clone());
                // The file is on disk; hand the path to the worker so it rereads the bytes
                // at upload time (the dbe6bc8 upload-race fix). The path is never logged.
                self.request_sync(SyncRequest::Upload(path));
            }
            Err(error) => eprintln!("fit write failed: {error}"),
        }
    }

    /// Write one ride under a unique name, index its summary and publish the list.
    fn write_history(&mut self, activity: fit::Activity, dir: &Path) {
        let unix = activity.start().unix();
        let id = history::unique_activity_id(dir, unix);
        let path = dir.join(format!("{id}.fit"));
        let summary = history::summarize(
            &activity,
            self.settings.ftp_watts,
            id,
            format!("Ride {}", history::civil_date_time(unix)),
            Some(path.clone()),
        );
        let temp = path.with_extension("tmp");
        match std::fs::write(&temp, activity.encode()).and_then(|_| std::fs::rename(&temp, &path)) {
            Ok(()) => {
                self.activity = Some(path.clone());
                self.history.insert(summary);
                self.publish(ServiceEventBody::Activities(self.history.history()));
                // The path is private; the worker rereads the file at upload time.
                self.request_sync(SyncRequest::Upload(path));
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temp);
                eprintln!("fit write failed: {error}");
            }
        }
    }

    /// Remove a ride's FIT file and its summary. A missing file is not an error; any other
    /// failure is reported alongside the rows that remain.
    pub(super) fn delete_activity(&mut self, id: &str) {
        let Some(summary) = self.history.find(id).cloned() else {
            self.report_error(format!("unknown activity: {id}"));
            return;
        };
        if let Some(path) = &summary.fit {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => self
                    .history
                    .set_error(format!("could not remove the FIT file: {error}")),
            }
            if self.activity.as_deref() == Some(path.as_path()) {
                self.activity = None;
            }
        }
        self.history.remove(id);
        self.publish(ServiceEventBody::Activities(self.history.history()));
        if self.activity.is_none() {
            let snapshot = self.snapshot();
            self.publish(ServiceEventBody::Snapshot(snapshot));
        }
    }
}
