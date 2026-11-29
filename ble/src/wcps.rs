//! Wahoo's proprietary fitness machine control point.
//!
//! The last fallback in the control priority. Reference:
//! `src/ble/wcps/control-point.js`. Wahoo has no resistance target; SIM travels
//! as a grade and ERG as watts.

pub const OP_UNLOCK: u8 = 0x20;
pub const OP_SET_ERG: u8 = 0x42;
pub const OP_SET_GRADE: u8 = 0x46;

/// `[0x20, 0xEE, 0xFC]`: the unlock code Wahoo expects before accepting control.
pub fn request_control() -> [u8; 3] {
    [OP_UNLOCK, 0xEE, 0xFC]
}

/// `[0x42, watts lo, watts hi]`.
pub fn set_erg(watts: u16) -> Vec<u8> {
    let mut out = vec![OP_SET_ERG];
    out.extend_from_slice(&watts.min(65534).to_le_bytes());
    out
}

/// `[0x46, grade lo, grade hi]` with `(grade / 100 + 1) * 32768` quantisation.
pub fn set_grade(grade_percent: f64) -> Vec<u8> {
    let raw = ((grade_percent / 100.0 + 1.0) * 32768.0).clamp(0.0, 65535.0) as u16;
    let mut out = vec![OP_SET_GRADE];
    out.extend_from_slice(&raw.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erg_is_watts_little_endian() {
        assert_eq!(set_erg(250), vec![0x42, 0xFA, 0x00]);
    }

    #[test]
    fn flat_grade_is_half_scale() {
        assert_eq!(set_grade(0.0), vec![0x46, 0x00, 0x80]);
        assert_eq!(set_grade(7.0), vec![0x46, 0xF5, 0x88]);
    }
}
