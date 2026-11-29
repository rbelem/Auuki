//! ANT+ FE-C tunnelled over the Garmin FEC GATT service.
//!
//! [`frame`] is the acknowledged-data envelope, [`pages`] the data pages. The
//! behavioural reference is `src/ble/fec/`.

pub mod frame;
pub mod pages;
