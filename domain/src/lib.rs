//! Pure domain logic for Auuki.
//!
//! The crate owns two boundaries:
//!
//! * [parse_zwo] turns an external ZWO document into a typed [Workout].
//! * [physics] converts power, slope and speed for the ride simulation.
//!
//! Nothing here reads files, clocks or devices, so the service layer can call
//! it from any thread and the UI layer can mirror it in tests.

mod elements;
mod error;
pub mod model;
mod parse;
pub mod physics;
mod write;
pub mod xml;

pub use error::{ParseError, WriteError};
pub use model::{
    CadenceTarget, Duration, HrTarget, Interval, Meta, PowerTarget, SlopeTarget, Step, StepBody,
    StepKind, Target, TextEvent, Workout,
};
pub use parse::parse_zwo;
pub use write::write_zwo;
