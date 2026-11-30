//! FTMS 4.9 Indoor Bike Data.
//!
//! Flag semantics come from `src/ble/ftms/indoor-bike-data.js`. Bit 0 is inverted:
//! the flag means instantaneous speed is *absent*. A frame that ends early keeps
//! the fields it already decoded and drops the rest, which is what the JS
//! `reduce` does; a truncated tail must not shift the fields before it.

use crate::reader::Reader;

/// The bits of an Indoor Bike Data flags field.
pub mod flags {
    pub const SPEED_ABSENT: u16 = 1 << 0;
    pub const AVERAGE_SPEED: u16 = 1 << 1;
    pub const CADENCE: u16 = 1 << 2;
    pub const AVERAGE_CADENCE: u16 = 1 << 3;
    pub const DISTANCE: u16 = 1 << 4;
    pub const RESISTANCE: u16 = 1 << 5;
    pub const POWER: u16 = 1 << 6;
    pub const AVERAGE_POWER: u16 = 1 << 7;
    pub const EXPANDED_ENERGY: u16 = 1 << 8;
    pub const HEART_RATE: u16 = 1 << 9;
    pub const METABOLIC_EQUIVALENT: u16 = 1 << 10;
    pub const ELAPSED_TIME: u16 = 1 << 11;
    pub const REMAINING_TIME: u16 = 1 << 12;
}

/// One Indoor Bike Data notification.
///
/// Units are normalised at the boundary: kilometres per hour, revolutions per
/// minute, watts, metres, beats per minute. The wire resolutions (0.01 kph,
/// 0.5 rpm) do not leak out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IndoorBikeData {
    pub flags: u16,
    pub speed_kph: Option<f64>,
    pub average_speed_kph: Option<f64>,
    pub cadence_rpm: Option<f64>,
    pub average_cadence_rpm: Option<f64>,
    pub distance_m: Option<u32>,
    pub resistance_level: Option<u16>,
    /// FTMS declares instantaneous power as uint16, unlike CPS's int16.
    pub power_w: Option<u16>,
    pub average_power_w: Option<u16>,
    pub heart_rate_bpm: Option<u8>,
    pub metabolic_equivalent: Option<u8>,
}

impl IndoorBikeData {
    /// A sample with only the fields power automation needs.
    pub fn power_sample(&self) -> Option<crate::source::PowerSample> {
        self.power_w.map(|watts| crate::source::PowerSample {
            // A uint16 field can exceed what the signed sample carries; saturate
            // rather than wrap into a negative wattage.
            watts: i16::try_from(watts).unwrap_or(i16::MAX),
            cadence_rpm: self.cadence_rpm,
            speed_kph: self.speed_kph,
            // A trainer that proxies a strap reports beats here, not on an HRS link.
            heart_rate_bpm: self.heart_rate_bpm.map(u16::from),
        })
    }
}

/// Decode one FTMS Indoor Bike Data frame.
pub fn decode(bytes: &[u8]) -> Result<IndoorBikeData, crate::DecodeError> {
    let mut reader = Reader::new(bytes);
    let flags = reader.u16("flags")?;
    let mut data = IndoorBikeData {
        flags,
        ..IndoorBikeData::default()
    };

    macro_rules! take {
        ($len:expr, $field:literal, $parse:ident, $set:expr) => {
            match reader.bytes($len, $field) {
                Ok(raw) => $set($parse(raw)),
                // Tolerant tail, like the JS reduce: keep what we have.
                Err(_) => return Ok(data),
            }
        };
    }

    if flags & flags::SPEED_ABSENT == 0 {
        take!(2, "instantaneous speed", u16_at, |raw| data.speed_kph =
            Some(f64::from(raw) * 0.01));
    }
    if flags & flags::AVERAGE_SPEED != 0 {
        take!(2, "average speed", u16_at, |raw| data.average_speed_kph =
            Some(f64::from(raw) * 0.01));
    }
    if flags & flags::CADENCE != 0 {
        take!(2, "instantaneous cadence", u16_at, |raw| data.cadence_rpm =
            Some(f64::from(raw) * 0.5));
    }
    if flags & flags::AVERAGE_CADENCE != 0 {
        take!(2, "average cadence", u16_at, |raw| data
            .average_cadence_rpm =
            Some(f64::from(raw) * 0.5));
    }
    if flags & flags::DISTANCE != 0 {
        take!(3, "total distance", u24_at, |raw| data.distance_m =
            Some(raw));
    }
    if flags & flags::RESISTANCE != 0 {
        take!(2, "resistance level", u16_at, |raw| data.resistance_level =
            Some(raw));
    }
    if flags & flags::POWER != 0 {
        take!(2, "instantaneous power", u16_at, |raw| data.power_w =
            Some(raw));
    }
    if flags & flags::AVERAGE_POWER != 0 {
        take!(2, "average power", u16_at, |raw| data.average_power_w =
            Some(raw));
    }
    // Expanded energy is consumed to keep later fields aligned, then dropped: a
    // trainer's cumulative counters are not a reliable ride total, and the
    // service derives energy from resolved power and moving time (ticket #36).
    if flags & flags::EXPANDED_ENERGY != 0 {
        take!(2, "total energy", i16_at, |_| {});
        take!(2, "energy per hour", i16_at, |_| {});
        take!(1, "energy per minute", u8_at, |_| {});
    }
    if flags & flags::HEART_RATE != 0 {
        take!(1, "heart rate", u8_at, |raw| data.heart_rate_bpm =
            Some(raw));
    }
    if flags & flags::METABOLIC_EQUIVALENT != 0 {
        take!(1, "metabolic equivalent", u8_at, |raw| data
            .metabolic_equivalent =
            Some(raw));
    }
    // The service owns the ride clock, so the trainer's elapsed and remaining
    // times are consumed only to keep the frame aligned and then dropped.
    if flags & flags::ELAPSED_TIME != 0 {
        take!(2, "elapsed time", u16_at, |_| {});
    }
    if flags & flags::REMAINING_TIME != 0 {
        take!(2, "remaining time", u16_at, |_| {});
    }

    Ok(data)
}

fn u8_at(raw: &[u8]) -> u8 {
    raw[0]
}

fn u16_at(raw: &[u8]) -> u16 {
    u16::from_le_bytes([raw[0], raw[1]])
}

fn i16_at(raw: &[u8]) -> i16 {
    u16_at(raw) as i16
}

fn u24_at(raw: &[u8]) -> u32 {
    u32::from(raw[0]) | (u32::from(raw[1]) << 8) | (u32::from(raw[2]) << 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_speed_cadence_and_power() {
        // flags 0x0044: speed present (bit 0 clear), cadence, power.
        let frame = [0x44, 0x00, 0xC4, 0x09, 0xB4, 0x00, 0xD2, 0x00];
        let data = decode(&frame).expect("frame decodes");

        assert_eq!(data.speed_kph, Some(25.0));
        assert_eq!(data.cadence_rpm, Some(90.0));
        assert_eq!(data.power_w, Some(210));
        assert_eq!(data.heart_rate_bpm, None);
    }

    #[test]
    fn a_power_only_frame_decodes_zero_watts() {
        // flags 0x0041: speed absent (bit 0 set), power present.
        let frame = [0x41, 0x00, 0x00, 0x00];
        let data = decode(&frame).expect("frame decodes");
        assert_eq!(data.power_w, Some(0));
        assert_eq!(data.speed_kph, None);
        assert_eq!(data.power_sample().map(|sample| sample.watts), Some(0));
    }

    #[test]
    fn a_full_scale_uint16_power_saturates_instead_of_wrapping() {
        let frame = [0x41, 0x00, 0xFF, 0xFF];
        let data = decode(&frame).expect("frame decodes");
        assert_eq!(data.power_w, Some(65535));
        assert_eq!(
            data.power_sample().map(|sample| sample.watts),
            Some(i16::MAX)
        );
    }

    #[test]
    fn a_truncated_tail_keeps_earlier_fields_aligned() {
        // Power and heart-rate flags set; the heart-rate byte is missing.
        let frame = [0x41, 0x02, 0x2C, 0x01];
        let data = decode(&frame).expect("frame decodes");
        assert_eq!(data.power_w, Some(300));
        assert_eq!(data.heart_rate_bpm, None);
    }

    #[test]
    fn dropped_energy_and_time_fields_keep_heart_rate_aligned() {
        // flags 0x0B45: speed absent, cadence, power, expanded energy, heart
        // rate and elapsed time present. The energy and time bytes are skipped;
        // the heart rate that follows them must still decode.
        let frame = [
            0x45, 0x0B, // flags
            0xB4, 0x00, // cadence 180 -> 90 rpm
            0xC8, 0x00, // power 200 W
            0x64, 0x00, 0xE8, 0x03, 0x0A, // energy: dropped
            0x8E, // heart rate 142
            0x3C, 0x00, // elapsed 60 s: dropped
        ];
        let data = decode(&frame).expect("frame decodes");
        assert_eq!(data.speed_kph, None);
        assert_eq!(data.cadence_rpm, Some(90.0));
        assert_eq!(data.power_w, Some(200));
        assert_eq!(data.heart_rate_bpm, Some(142));
    }

    #[test]
    fn a_frame_shorter_than_the_flags_is_an_error() {
        assert!(decode(&[0x40]).is_err());
    }
}
