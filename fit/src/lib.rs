//! FIT activity recording for Auuki.
//!
//! Three pieces, each usable on its own:
//!
//! * [FitWriter] and the typed messages in [messages] turn semantic values into
//!   a valid FIT file with a correct header CRC and file CRC (ef8c8fa).
//! * [Recording] is the lap and event reducer. [Activity::encode] assembles the
//!   file. [Recording::invariants_hold] states the historically fixed bugs as
//!   predicates on the result.
//! * [Recorder] consumes the service's recording effects at 1 Hz, so the file
//!   path is testable without a bike, a clock, or a UI.
//!
//! The crate has no I/O. It depends only on serde so a service can persist the
//! open recorder and resume it after a crash.

pub mod course;
pub mod crc;
pub mod decode;
pub mod header;
pub mod messages;
pub mod recorder;
pub mod recording;
pub mod upload;
pub mod value;
pub mod writer;

pub use course::{decode_course, Course, CourseError, CoursePoint, CourseSegment};
pub use decode::{decode, DecodeError, DecodedFile, DecodedRecord};
pub use header::{FileHeader, HeaderError, HEADER_LEN};
pub use recorder::{Effect, Recorder};
pub use recording::{
    lap_timer, Activity, EventKind, Lap, RecordSample, Recording, RecordingState, Sample, Summary,
    TimerEvent,
};
pub use upload::{
    begin, complete, ActivityRecord, Service, Status, UploadError, UploadState, UploadStatus,
};
pub use value::{BaseType, DataMessage, Field, Millis, Scalar, Timestamp};
pub use writer::FitWriter;

/// Check a whole encoded activity: header CRC, declared data size, file CRC.
pub fn verify(file: &[u8]) -> Result<(), HeaderError> {
    FileHeader::verify(file)
}
