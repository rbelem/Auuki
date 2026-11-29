//! Upload status as a pure transition over an activity record.
//!
//! Commit dbe6bc8: the uploader captured the record, awaited the network call,
//! then wrote the status onto the captured copy. Any edit made while the
//! request was in flight was overwritten, and later uploads saw stale status.
//! The fix re-read the record after the request and wrote the status onto the
//! fresh copy. Here that is structural: [complete] takes the current record,
//! not the one captured by [begin].

/// Remote services an activity can be uploaded to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Strava,
    Intervals,
    TrainingPeaks,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    None,
    Success,
    Fail,
}

/// Per-service upload status stored on the activity record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadStatus {
    pub strava: Status,
    pub intervals: Status,
    pub training_peaks: Status,
}

impl UploadStatus {
    pub fn get(&self, service: Service) -> Status {
        match service {
            Service::Strava => self.strava,
            Service::Intervals => self.intervals,
            Service::TrainingPeaks => self.training_peaks,
        }
    }

    pub fn set(&mut self, service: Service, status: Status) {
        match service {
            Service::Strava => self.strava = status,
            Service::Intervals => self.intervals = status,
            Service::TrainingPeaks => self.training_peaks = status,
        }
    }
}

/// The stored activity record. version is the storage revision of every field
/// except upload status, which a completed upload writes in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityRecord {
    pub id: u64,
    pub version: u64,
    pub status: UploadStatus,
}

/// The record an upload was started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadState {
    pub service: Service,
    pub base_version: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadError {
    /// The current record is older than the one the upload started from.
    StaleRecord { current: u64, expected: u64 },
}

pub fn begin(record: &ActivityRecord, service: Service) -> UploadState {
    UploadState {
        service,
        base_version: record.version,
    }
}

/// Write the outcome onto the record as it exists now.
///
/// The returned record keeps the current version and the current status of the
/// other services. Only this service's slot changes.
pub fn complete(
    current: &ActivityRecord,
    state: UploadState,
    success: bool,
) -> Result<ActivityRecord, UploadError> {
    if current.version < state.base_version {
        return Err(UploadError::StaleRecord {
            current: current.version,
            expected: state.base_version,
        });
    }

    let mut next = *current;
    let status = if success {
        Status::Success
    } else {
        Status::Fail
    };
    next.status.set(state.service, status);
    Ok(next)
}
