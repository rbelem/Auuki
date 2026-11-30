//! Headless session service for Auuki.
//!
//! The service owns the authoritative recording session, the 1-second clock,
//! and the typed RPC surface the UI attaches to. It has no UI dependency.

pub mod auth;
mod controls;
pub mod history;
mod link;
pub mod metrics;
pub mod net;
pub mod radio;
pub mod restore;
pub mod ride;
pub mod rpc;
pub mod series;
pub mod service;
pub mod session;
pub mod settings;
pub mod state;
pub mod stats;
pub mod sync;
mod target;
pub mod timer;
pub mod workout;

pub use session::{
    invariants_hold, transition, Effect, Event, Session, WatchStatus, WorkoutStatus,
};
