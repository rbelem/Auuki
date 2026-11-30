//! Bluetooth SIG Heart Rate Service measurement (characteristic 0x2A37).
//!
//! `src/ble/hrs/heart-rate-measurement.js` is the reference. The flags byte is
//! the whole protocol: bit 0 widens the heart rate to uint16, bits 1 and 2 carry
//! sensor contact, bit 3 adds energy expenditure, bit 4 adds a run of RR
//! intervals to the end of the frame. Everything else stays as the wire sent it.
//!
//! Two behaviours are copied from the JS on purpose. A frame that ends before a
//! field its flags declared is an error, because `DataView.get*` throws there. A
//! trailing odd byte after the RR intervals is dropped, because the reference
//! loop only runs while two bytes remain.

use crate::reader::Reader;

/// The bits of a Heart Rate Measurement flags byte.
pub mod flags {
    pub const HEART_RATE_VALUE_U16: u8 = 1 << 0;
    pub const SENSOR_CONTACT_STATUS: u8 = 1 << 1;
    pub const SENSOR_CONTACT_SUPPORTED: u8 = 1 << 2;
    pub const ENERGY_EXPENDITURE: u8 = 1 << 3;
    pub const RR_INTERVAL: u8 = 1 << 4;
}

/// One Heart Rate Measurement notification.
///
/// `sensor_contact_status` is the raw flags bit, as in the JS; it only means
/// anything when `sensor_contact_supported` is set. RR intervals are normalised
/// from the wire's 1/1024 s ticks at this boundary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeartRateMeasurement {
    pub heart_rate: u16,
    pub sensor_contact_supported: bool,
    pub sensor_contact_status: bool,
    pub energy_expenditure: Option<u16>,
    pub rr_interval_s: Vec<f64>,
}

/// Decode one Heart Rate Measurement frame.
pub fn decode(bytes: &[u8]) -> Result<HeartRateMeasurement, crate::DecodeError> {
    let mut reader = Reader::new(bytes);
    let flags = reader.u8("flags")?;

    let heart_rate = if flags & flags::HEART_RATE_VALUE_U16 != 0 {
        reader.u16("heart rate")?
    } else {
        u16::from(reader.u8("heart rate")?)
    };

    let energy_expenditure = if flags & flags::ENERGY_EXPENDITURE != 0 {
        Some(reader.u16("energy expenditure")?)
    } else {
        None
    };

    let mut rr_interval_s = Vec::new();
    if flags & flags::RR_INTERVAL != 0 {
        // The reference stops at the last whole pair, so an odd tail is ignored.
        while reader.remaining() >= 2 {
            let ticks = reader.u16("rr interval")?;
            rr_interval_s.push(f64::from(ticks) / 1024.0);
        }
    }

    Ok(HeartRateMeasurement {
        heart_rate,
        sensor_contact_supported: flags & flags::SENSOR_CONTACT_SUPPORTED != 0,
        sensor_contact_status: flags & flags::SENSOR_CONTACT_STATUS != 0,
        energy_expenditure,
        rr_interval_s,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_uint8_heart_rate() {
        let data = decode(&[0, 81]).expect("frame decodes");

        assert_eq!(data.heart_rate, 81);
        assert_eq!(data.sensor_contact_supported, false);
        assert_eq!(data.sensor_contact_status, false);
        assert_eq!(data.energy_expenditure, None);
        assert_eq!(data.rr_interval_s, Vec::<f64>::new());
    }

    #[test]
    fn decodes_a_uint16_heart_rate() {
        // flags 0b00000001: bit 0 widens the heart rate to uint16.
        let data = decode(&[0b00000001, 44, 1]).expect("frame decodes");

        assert_eq!(data.heart_rate, 300);
        assert_eq!(data.sensor_contact_supported, false);
        assert_eq!(data.sensor_contact_status, false);
        assert_eq!(data.energy_expenditure, None);
    }

    #[test]
    fn decodes_one_rr_interval() {
        let data = decode(&[0b00010000, 67, 114, 3]).expect("frame decodes");

        assert_eq!(data.heart_rate, 67);
        assert_eq!(data.rr_interval_s, vec![882.0 / 1024.0]);
    }

    #[test]
    fn decodes_two_rr_intervals() {
        let data = decode(&[0b00010000, 68, 114, 3, 138, 3]).expect("frame decodes");

        assert_eq!(data.heart_rate, 68);
        assert_eq!(data.rr_interval_s, vec![882.0 / 1024.0, 906.0 / 1024.0]);
    }

    #[test]
    fn decodes_three_rr_intervals() {
        let data = decode(&[0b00010000, 103, 114, 3, 138, 3, 149, 4]).expect("frame decodes");

        assert_eq!(data.heart_rate, 103);
        assert_eq!(
            data.rr_interval_s,
            vec![882.0 / 1024.0, 906.0 / 1024.0, 1173.0 / 1024.0]
        );
    }

    #[test]
    fn decodes_rr_interval_and_energy_expenditure() {
        let data = decode(&[0b00011000, 67, 208, 7, 114, 3]).expect("frame decodes");

        assert_eq!(data.heart_rate, 67);
        assert_eq!(data.energy_expenditure, Some(2000));
        assert_eq!(data.rr_interval_s, vec![882.0 / 1024.0]);
    }

    #[test]
    fn decodes_energy_expenditure() {
        let data = decode(&[0b00001000, 67, 208, 7]).expect("frame decodes");

        assert_eq!(data.heart_rate, 67);
        assert_eq!(data.energy_expenditure, Some(2000));
        assert_eq!(data.rr_interval_s, Vec::<f64>::new());
    }

    #[test]
    fn decodes_energy_expenditure_with_a_uint16_heart_rate() {
        let data = decode(&[0b00001001, 44, 1, 208, 7]).expect("frame decodes");

        assert_eq!(data.heart_rate, 300);
        assert_eq!(data.energy_expenditure, Some(2000));
    }

    #[test]
    fn decodes_sensor_contact_supported_without_contact() {
        let data = decode(&[0b00000100, 67]).expect("frame decodes");

        assert_eq!(data.heart_rate, 67);
        assert_eq!(data.sensor_contact_supported, true);
        assert_eq!(data.sensor_contact_status, false);
    }

    #[test]
    fn decodes_sensor_contact_supported_with_contact() {
        let data = decode(&[0b00000110, 67]).expect("frame decodes");

        assert_eq!(data.heart_rate, 67);
        assert_eq!(data.sensor_contact_supported, true);
        assert_eq!(data.sensor_contact_status, true);
    }

    #[test]
    fn an_empty_frame_is_truncated() {
        assert_eq!(
            decode(&[]),
            Err(crate::DecodeError::Truncated { field: "flags" })
        );
    }

    #[test]
    fn a_truncated_uint16_heart_rate_is_an_error() {
        assert_eq!(
            decode(&[0b00000001, 44]),
            Err(crate::DecodeError::Truncated {
                field: "heart rate"
            })
        );
    }
}
