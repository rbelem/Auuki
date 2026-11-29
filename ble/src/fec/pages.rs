//! FEC data pages this crate writes and reads.
//!
//! Page 49 target power, 48 basic resistance, 51 track resistance. Each encoder
//! returns the eight payload bytes; [`super::frame::wrap`] adds the envelope.
//!
//! Grade on page 51 is *not* a direct copy of the JS. `DataPage51.encode` adds
//! `offset / resolution` (200 / 0.01 = 20000) where ANT+ defines
//! `grade * 100 + 200`, so an upstream descent of -2% would overflow the field.
//! This port follows ANT+ FE-C: `encoded = round(grade_percent * 100) + 200`.

use crate::target::SimulationParameters;

pub const PAGE_BASIC_RESISTANCE: u8 = 48;
pub const PAGE_TARGET_POWER: u8 = 49;
pub const PAGE_TRACK_RESISTANCE: u8 = 51;

/// Page 49: target power at 0.25 W, little-endian at bytes 6..8.
pub fn encode_target_power(watts: u16) -> [u8; 8] {
    let mut payload = [0u8; 8];
    payload[0] = PAGE_TARGET_POWER;
    let raw = (f64::from(watts) / 0.25).floor().clamp(0.0, 65535.0) as u16;
    payload[6..8].copy_from_slice(&raw.to_le_bytes());
    payload
}

/// Page 48: basic resistance at 0.5 percent per unit, byte 7 on the 0..100 scale.
pub fn encode_basic_resistance(percent: i16) -> [u8; 8] {
    let mut payload = [0u8; 8];
    payload[0] = PAGE_BASIC_RESISTANCE;
    payload[7] = (f64::from(percent) / 0.5).floor().clamp(0.0, 255.0) as u8;
    payload
}

/// Page 51: track resistance. Grade at 0.01 percent offset 200, Crr at 0.00005.
pub fn encode_track_resistance(params: SimulationParameters) -> [u8; 8] {
    let mut payload = [0u8; 8];
    payload[0] = PAGE_TRACK_RESISTANCE;
    let grade = (params.grade_percent * 100.0).round() as i32 + 200;
    let raw = grade.clamp(0, 65535) as u16;
    payload[5..7].copy_from_slice(&raw.to_le_bytes());
    payload[7] = (params.crr / 0.00005).round().clamp(0.0, 255.0) as u8;
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_power_is_quarter_watt_units() {
        let payload = encode_target_power(200);
        assert_eq!(payload[0], 49);
        assert_eq!(&payload[6..8], &[0x20, 0x03]);
    }

    #[test]
    fn basic_resistance_is_half_percent_units() {
        let payload = encode_basic_resistance(50);
        assert_eq!(payload[0], 48);
        assert_eq!(payload[7], 100);
    }

    #[test]
    fn a_seven_percent_grade_is_offset_200_at_one_hundredth() {
        let payload = encode_track_resistance(SimulationParameters::with_grade(7.0));
        assert_eq!(payload[0], 51);
        assert_eq!(&payload[5..7], &[0x84, 0x03]); // 900
        assert_eq!(payload[7], 80); // 0.004 / 0.00005
    }

    #[test]
    fn descents_stay_inside_the_field() {
        let payload = encode_track_resistance(SimulationParameters::with_grade(-2.0));
        assert_eq!(&payload[5..7], &[0u8, 0u8]); // -200 -> 0
    }
}
