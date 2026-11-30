//! Trainer radio for Auuki: a typed BLE device model, protocol codecs, and the
//! seam where real power enters the service.
//!
//! Four layers, deliberately separate:
//!
//! - [`device`]: the connection machine. Pure `transition(state, event) ->
//!   (state, effects)`, ported from `src/ble/connectable.js` and the historical
//!   fixes around it.
//! - [`profile`]: which services a discovered device offers and which ones the
//!   shell is allowed to set up.
//! - [`ftms`], [`fec`], [`cps`]: byte codecs for indoor bike data, trainer
//!   pages and cycling power. Pure, no I/O, tested against frames taken from the
//!   JavaScript reference.
//! - [`source`]: the `PowerSource` / `TrainerControl` traits, a scripted
//!   simulator, and the 1-second sampler that keeps the session reducer honest.
//!
//! # What reaches the service
//!
//! The service takes power as `CoreMsg::PowerSample(i32)`, which the core applies
//! as `Event::PowerSample`. A transport thread only needs to call
//! `inbox.send(CoreMsg::PowerSample(sample.watts.into()))` once per second;
//! auto-pause, auto-resume and auto-start then run on live data.
//!
//! # What is verified here and what is not
//!
//! Verified offline: every codec against golden frames, the connection machine's
//! invariants, the setup priority, and an end-to-end test that pushes decoded
//! FTMS frames through the real session reducer (see `service/tests/live_power.rs`).
//!
//! Not verified: the `radio` feature with a physical trainer. It compiles on
//! Linux through BlueZ and on Android through btleplug's JNI backend, but this
//! repository has no hardware in the loop and no BLE adapter in CI. There is no
//! fake radio behind the default build: only [`source::SimulatedPowerSource`],
//! which is labelled as a script and never pretends to be a device.
//!
//! # Platform notes for the radio
//!
//! - Linux: BlueZ must be running; the build needs `pkg-config` and `libdbus-1`.
//! - Android: btleplug's `jni` backend writes through the Java Bluetooth stack.
//!   The host must hold `BLUETOOTH_SCAN` and `BLUETOOTH_CONNECT` and call from a
//!   process with a JVM attached (the Android app, not a plain `cargo run`).
//! - iOS: CoreBluetooth is available to btleplug, but background modes and
//!   restoration are host-app work that this crate does not do.
//! - Web Bluetooth: not needed for the native service. The PWA keeps its own
//!   Web Bluetooth stack until cutover.

pub mod core_temp;
pub mod cps;
pub mod cscs;
pub mod device;
pub mod fec;
pub mod ftms;
pub mod hrs;
pub mod moxy;
pub mod open_bike_control;
pub mod profile;
pub mod race_controller;
pub mod source;
pub mod target;
pub mod uuids;
pub mod wcps;

#[cfg(feature = "radio")]
pub mod radio;
#[cfg(feature = "radio")]
pub mod sensor_radio;

mod reader;

pub use device::{transition, DeviceEvent, DeviceState, Effect, LinkError};
pub use open_bike_control::{ButtonAction, ButtonKind, ButtonMessage, ButtonState};
pub use profile::{
    infer_role, plan_services, ControlService, ServiceKind, ServiceProfile, SetupPlan,
};
pub use race_controller::RaceControllerMessage;
#[cfg(feature = "radio")]
pub use sensor_radio::SensorRadio;
pub use source::{
    pump_samples, ControlMessage, DeviceInfo, DeviceRole, LinkEvent, PowerSample, PowerSampler,
    PowerSource, SensorReading, SimulatedPowerSource, SourceError, TrainerControl,
};
pub use target::{encode_target, request_control, SimulationParameters, TrainerTarget};

/// A frame or a target that cannot be interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The buffer ended before a field the flags declared present.
    Truncated { field: &'static str },
    /// The frame did not start with the header this protocol defines.
    BadHeader,
    /// The trailing checksum did not match the payload.
    BadChecksum { expected: u8, found: u8 },
    /// A well-formed frame carrying a data page this crate does not decode.
    UnknownDataPage(u8),
}

impl core::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DecodeError::Truncated { field } => write!(f, "frame ended before {field}"),
            DecodeError::BadHeader => write!(f, "unexpected frame header"),
            DecodeError::BadChecksum { expected, found } => {
                write!(f, "checksum {found:#04x}, expected {expected:#04x}")
            }
            DecodeError::UnknownDataPage(page) => write!(f, "unknown data page {page}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// A target the chosen control service cannot express.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// This control service has no encoding for that target.
    Unsupported,
}
