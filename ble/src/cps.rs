//! Bluetooth SIG Cycling Power Service measurement (characteristic 0x2A63).
//!
//! `src/ble/cps/cycling-power-measurement.js` is the reference. Power is the one
//! field every frame carries. Crank revolutions and event time are exposed raw;
//! deriving cadence from them needs the reference's rate-adjusting state machine
//! (`RevsOverTime` + `RateAdjuster`), which this port does not have yet. FTMS
//! trainers send cadence directly, so the trainer path does not depend on it.

use crate::reader::Reader;

pub mod flags {
    pub const PEDAL_POWER_BALANCE: u16 = 1 << 0;
    pub const ACCUMULATED_TORQUE: u16 = 1 << 2;
    pub const WHEEL_REVOLUTION_DATA: u16 = 1 << 4;
    pub const CRANK_REVOLUTION_DATA: u16 = 1 << 5;
    pub const EXTREME_FORCE_MAGNITUDES: u16 = 1 << 6;
    pub const EXTREME_TORQUE_MAGNITUDES: u16 = 1 << 7;
    pub const EXTREME_ANGLES: u16 = 1 << 8;
    pub const TOP_DEAD_SPOT: u16 = 1 << 9;
    pub const BOTTOM_DEAD_SPOT: u16 = 1 << 10;
    pub const ACCUMULATED_ENERGY: u16 = 1 << 11;
}

/// One Cycling Power Measurement notification.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpsMeasurement {
    pub flags: u16,
    pub power_w: i16,
    pub pedal_power_balance: Option<f64>,
    pub accumulated_torque: Option<f64>,
    pub cumulative_wheel_revolutions: Option<u32>,
    pub last_wheel_event_time_s: Option<f64>,
    pub cumulative_crank_revolutions: Option<u16>,
    pub last_crank_event_time_s: Option<f64>,
    pub accumulated_energy_kj: Option<u16>,
}

impl CpsMeasurement {
    pub fn power_sample(&self) -> crate::source::PowerSample {
        crate::source::PowerSample {
            watts: self.power_w,
            cadence_rpm: None,
            speed_kph: None,
            heart_rate_bpm: None,
            rr_interval_s: Default::default(),
        }
    }
}

/// Decode a cycling power measurement. Flags and power are mandatory; optional
/// fields are dropped on a short frame, as the JS decode does.
pub fn decode(bytes: &[u8]) -> Result<CpsMeasurement, crate::DecodeError> {
    let mut reader = Reader::new(bytes);
    let flags = reader.u16("flags")?;
    let power_w = reader.i16("instantaneous power")?;
    let mut data = CpsMeasurement {
        flags,
        power_w,
        ..CpsMeasurement::default()
    };

    macro_rules! take {
        ($len:expr, $field:literal, $parse:ident, $set:expr) => {
            match reader.bytes($len, $field) {
                Ok(raw) => $set($parse(raw)),
                Err(_) => return Ok(data),
            }
        };
    }

    if flags & flags::PEDAL_POWER_BALANCE != 0 {
        take!(1, "pedal power balance", u8_at, |raw| data
            .pedal_power_balance =
            Some(f64::from(raw) * 0.5));
    }
    if flags & flags::ACCUMULATED_TORQUE != 0 {
        take!(2, "accumulated torque", u16_at, |raw| data
            .accumulated_torque =
            Some(f64::from(raw) / 32.0));
    }
    if flags & flags::WHEEL_REVOLUTION_DATA != 0 {
        take!(4, "cumulative wheel revolutions", u32_at, |raw| data
            .cumulative_wheel_revolutions =
            Some(raw));
        take!(2, "last wheel event time", u16_at, |raw| data
            .last_wheel_event_time_s =
            Some(f64::from(raw) / 2048.0));
    }
    if flags & flags::CRANK_REVOLUTION_DATA != 0 {
        take!(2, "cumulative crank revolutions", u16_at, |raw| data
            .cumulative_crank_revolutions =
            Some(raw));
        take!(2, "last crank event time", u16_at, |raw| data
            .last_crank_event_time_s =
            Some(f64::from(raw) / 1024.0));
    }
    if flags & flags::EXTREME_FORCE_MAGNITUDES != 0 {
        take!(4, "extreme force magnitudes", _raw, |_| {});
    }
    if flags & flags::EXTREME_TORQUE_MAGNITUDES != 0 {
        take!(4, "extreme torque magnitudes", _raw, |_| {});
    }
    if flags & flags::EXTREME_ANGLES != 0 {
        take!(3, "extreme angles", _raw, |_| {});
    }
    if flags & flags::TOP_DEAD_SPOT != 0 {
        take!(2, "top dead spot angle", u16_at, |_| {});
    }
    if flags & flags::BOTTOM_DEAD_SPOT != 0 {
        take!(2, "bottom dead spot angle", u16_at, |_| {});
    }
    if flags & flags::ACCUMULATED_ENERGY != 0 {
        take!(2, "accumulated energy", u16_at, |raw| data
            .accumulated_energy_kj =
            Some(raw));
    }

    Ok(data)
}

fn u8_at(raw: &[u8]) -> u8 {
    raw[0]
}

fn u16_at(raw: &[u8]) -> u16 {
    u16::from_le_bytes([raw[0], raw[1]])
}

fn u32_at(raw: &[u8]) -> u32 {
    u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])
}

fn _raw(raw: &[u8]) -> &[u8] {
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_reference_example() {
        // '30-00-21-00-2A-00-00-00-C4-60-12-00-F7-04' from the JS comments.
        let frame = [
            0x30, 0x00, 0x21, 0x00, 0x2A, 0x00, 0x00, 0x00, 0xC4, 0x60, 0x12, 0x00, 0xF7, 0x04,
        ];
        let data = decode(&frame).expect("frame decodes");

        assert_eq!(data.power_w, 33);
        assert_eq!(data.cumulative_wheel_revolutions, Some(42));
        assert_eq!(data.cumulative_crank_revolutions, Some(18));
        assert_eq!(data.last_crank_event_time_s, Some(0x04F7 as f64 / 1024.0));
    }

    #[test]
    fn a_power_only_frame_reads_zero() {
        let data = decode(&[0x00, 0x00, 0x00, 0x00]).expect("frame decodes");
        assert_eq!(data.power_w, 0);
        assert_eq!(data.power_sample().watts, 0);
    }

    #[test]
    fn a_negative_power_is_signed() {
        let data = decode(&[0x00, 0x00, 0xFE, 0xFF]).expect("frame decodes");
        assert_eq!(data.power_w, -2);
    }

    #[test]
    fn a_short_header_is_an_error() {
        assert!(decode(&[0x00, 0x00, 0x21]).is_err());
    }
}
