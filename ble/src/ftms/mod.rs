//! Bluetooth SIG Fitness Machine Service (FTMS).
//!
//! Decoding is in [`indoor_bike_data`] (characteristic 0x2AD2), control in
//! [`control_point`] (0x2AD9). The behavioural reference is `src/ble/ftms/`.

pub mod control_point;
pub mod indoor_bike_data;
