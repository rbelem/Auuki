//! CORE body-temperature measurement (characteristic 0x00002101).
//!
//! `src/ble/ct/core-body-temperature.js` is the reference. Core temperature is
//! mandatory; skin temperature, the reserved word, quality/state and heart rate
//! are flags-gated. Temperatures are in hundredths of a degree and are converted
//! to Celsius at this boundary when the frame declares Fahrenheit.

use crate::reader::Reader;

pub mod flags {
    pub const SKIN_TEMPERATURE: u8 = 1 << 0;
    pub const CORE_RESERVED: u8 = 1 << 1;
    pub const QUALITY_AND_STATE: u8 = 1 << 2;
    pub const TEMPERATURE_UNIT_FAHRENHEIT: u8 = 1 << 3;
    pub const HEART_RATE: u8 = 1 << 4;
}

/// One CORE body-temperature notification, in Celsius.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoreTempMeasurement {
    pub core_c: f64,
    pub skin_c: Option<f64>,
    pub quality_and_state: Option<u8>,
    pub heart_rate_bpm: Option<u8>,
}

/// Decode one Core Body Temperature frame.
///
/// A frame that ends before the flags or the core temperature is an error. A
/// frame that ends before an optional field keeps the fields it did carry, as
/// the reference's reduce does.
pub fn decode(bytes: &[u8]) -> Result<CoreTempMeasurement, crate::DecodeError> {
    let mut reader = Reader::new(bytes);
    let flags = reader.u8("flags")?;
    let core_raw = reader.i16("core body temperature")?;
    let fahrenheit = flags & flags::TEMPERATURE_UNIT_FAHRENHEIT != 0;

    let mut measurement = CoreTempMeasurement {
        core_c: as_celsius(core_raw, fahrenheit),
        ..CoreTempMeasurement::default()
    };

    if flags & flags::SKIN_TEMPERATURE != 0 {
        match reader.i16("skin temperature") {
            Ok(raw) => measurement.skin_c = Some(as_celsius(raw, fahrenheit)),
            Err(_) => return Ok(measurement),
        }
    }
    if flags & flags::CORE_RESERVED != 0 && reader.bytes(2, "core reserved").is_err() {
        return Ok(measurement);
    }
    if flags & flags::QUALITY_AND_STATE != 0 {
        match reader.u8("quality and state") {
            Ok(raw) => measurement.quality_and_state = Some(raw),
            Err(_) => return Ok(measurement),
        }
    }
    if flags & flags::HEART_RATE != 0 {
        match reader.u8("heart rate") {
            Ok(raw) => measurement.heart_rate_bpm = Some(raw),
            Err(_) => return Ok(measurement),
        }
    }
    Ok(measurement)
}

/// Hundredths of a degree to Celsius. The reference rounds a converted
/// Fahrenheit value to two decimals.
fn as_celsius(raw: i16, fahrenheit: bool) -> f64 {
    let value = f64::from(raw) * 0.01;
    if fahrenheit {
        (((value - 32.0) * 5.0 / 9.0) * 100.0).round() / 100.0
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // PWA example 1: core 38.12, skin 38.47.
    #[test]
    fn decodes_core_and_skin_in_celsius() {
        let data = decode(&[0x01, 0xE4, 0x0E, 0x07, 0x0F]).expect("frame decodes");
        assert_eq!(data.core_c, 38.12);
        assert_eq!(data.skin_c, Some(38.47));
        assert_eq!(data.quality_and_state, None);
        assert_eq!(data.heart_rate_bpm, None);
    }

    // PWA example 2: the full frame carries quality/state and heart rate.
    #[test]
    fn decodes_the_full_reference_frame() {
        let data =
            decode(&[0x17, 0xE4, 0x0E, 0x07, 0x0F, 0x00, 0x00, 0x13, 0x82]).expect("frame decodes");
        assert_eq!(data.core_c, 38.12);
        assert_eq!(data.skin_c, Some(38.47));
        assert_eq!(data.quality_and_state, Some(0x13));
        assert_eq!(data.heart_rate_bpm, Some(130));
    }

    #[test]
    fn a_core_only_frame_has_no_skin() {
        let data = decode(&[0x00, 0xE4, 0x0E]).expect("frame decodes");
        assert_eq!(data.core_c, 38.12);
        assert_eq!(data.skin_c, None);
    }

    #[test]
    fn fahrenheit_is_converted_to_celsius() {
        // 100.62 F is 38.12 C; flags 0x09 = skin + Fahrenheit.
        let data = decode(&[0x09, 0x4E, 0x27, 0x4E, 0x27]).expect("frame decodes");
        assert_eq!(data.core_c, 38.12);
        assert_eq!(data.skin_c, Some(38.12));
    }

    #[test]
    fn a_truncated_optional_field_keeps_what_it_carried() {
        // Skin is declared but its two bytes are missing.
        let data = decode(&[0x01, 0xE4, 0x0E]).expect("frame decodes");
        assert_eq!(data.core_c, 38.12);
        assert_eq!(data.skin_c, None);
    }

    #[test]
    fn a_frame_without_a_core_temperature_is_truncated() {
        assert_eq!(
            decode(&[0x00, 0xE4]),
            Err(crate::DecodeError::Truncated {
                field: "core body temperature"
            })
        );
    }
}
