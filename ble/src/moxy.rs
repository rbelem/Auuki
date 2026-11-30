//! Moxy muscle-oxygen sensor data (characteristic 0x6404D804).
//!
//! `src/ble/moxy/moxy.js` is the reference. The frame is nine bytes: a
//! two-byte sensor count, current and previous saturated haemoglobin in 0.1
//! percent steps, total haemoglobin in 0.01 g/dl steps, and a request-time flag.
//! The PWA's examples are the golden frames in the tests below.

use crate::reader::Reader;

/// One Moxy Sensor Data notification.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Smo2Measurement {
    /// Moxy's internal sample number. Not a metric; kept so the frame is lossless.
    pub sensor_count: u16,
    /// Current saturated haemoglobin, percent.
    pub current_percent: f64,
    /// Previous saturated haemoglobin, percent.
    pub previous_percent: f64,
    /// Total haemoglobin, g/dl.
    pub total_hemoglobin_gdl: f64,
    /// The sensor asks the host to set its clock.
    pub request_time_set: bool,
}

/// Decode one Moxy Sensor Data frame. The nine declared bytes are required;
/// trailing bytes are ignored, as in the reference.
pub fn decode(bytes: &[u8]) -> Result<Smo2Measurement, crate::DecodeError> {
    let mut reader = Reader::new(bytes);
    let sensor_count = reader.u16("sensor count")?;
    let current_percent = f64::from(reader.u16("current saturated hemoglobin")?) / 10.0;
    let previous_percent = f64::from(reader.u16("previous saturated hemoglobin")?) / 10.0;
    let total_hemoglobin_gdl = f64::from(reader.u16("total hemoglobin saturation")?) / 100.0;
    let request_time_set = reader.u8("request time set bit")? != 0;
    Ok(Smo2Measurement {
        sensor_count,
        current_percent,
        previous_percent,
        total_hemoglobin_gdl,
        request_time_set,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // PWA comment: CB-06 15-02 16-02 C0-04 00 -> 1739, 53.3, 53.4, 12.16, 0.
    #[test]
    fn decodes_the_reference_frame() {
        let data =
            decode(&[0xCB, 0x06, 0x15, 0x02, 0x16, 0x02, 0xC0, 0x04, 0x00]).expect("frame decodes");
        assert_eq!(data.sensor_count, 1739);
        assert_eq!(data.current_percent, 53.3);
        assert_eq!(data.previous_percent, 53.4);
        assert_eq!(data.total_hemoglobin_gdl, 12.16);
        assert!(!data.request_time_set);
    }

    #[test]
    fn decodes_the_next_reference_frame() {
        let data =
            decode(&[0xCC, 0x06, 0x12, 0x02, 0x12, 0x02, 0xC1, 0x04, 0x00]).expect("frame decodes");
        assert_eq!(data.current_percent, 53.0);
        assert_eq!(data.previous_percent, 53.0);
        assert_eq!(data.total_hemoglobin_gdl, 12.17);
    }

    #[test]
    fn a_request_time_set_bit_is_visible() {
        let data =
            decode(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]).expect("frame decodes");
        assert!(data.request_time_set);
    }

    #[test]
    fn a_short_frame_is_truncated() {
        assert_eq!(
            decode(&[0xCB, 0x06, 0x15, 0x02, 0x16, 0x02, 0xC0, 0x04]),
            Err(crate::DecodeError::Truncated {
                field: "request time set bit"
            })
        );
    }
}
