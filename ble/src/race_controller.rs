//! Race Controller measurement (characteristic 0x00000002).
//!
//! src/ble/rcs/race-controller-measurement.js is the reference, but it is a
//! stub: rcs.js declares an empty Crypto object and race-controller-measurement.js
//! compares a one-character string against numeric opcodes, so the PWA never
//! decodes a real frame. This port keeps the frame the PWA meant to read: a byte
//! opcode, then for a button report two flag bytes at offsets 2 and 4 where zero
//! means pressed.
//!
//! The encrypted handshake (control point, response characteristic, key exchange)
//! is not implemented in the reference and is not invented here. The role link
//! therefore decodes plaintext frames and reports Unknown for anything else.

/// A button report.
pub const OP_BUTTONS: u8 = 0x07;
/// A keep-alive frame.
pub const OP_IDLE: u8 = 0x15;

/// One Race Controller measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RaceControllerMessage {
    /// Nothing this port understands. Encrypted payloads land here until a
    /// key exchange exists.
    #[default]
    Unknown,
    /// No buttons and no input.
    Idle,
    /// The plus and minus paddles. The reference's convention is that zero means
    /// pressed.
    Buttons { plus: bool, minus: bool },
}

/// Decode one plaintext Race Controller measurement.
pub fn decode(bytes: &[u8]) -> RaceControllerMessage {
    match bytes.first().copied() {
        Some(OP_BUTTONS) => RaceControllerMessage::Buttons {
            plus: bytes.get(2).copied() == Some(0),
            minus: bytes.get(4).copied() == Some(0),
        },
        Some(OP_IDLE) => RaceControllerMessage::Idle,
        _ => RaceControllerMessage::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_at_the_plus_offset_means_pressed() {
        assert_eq!(
            decode(&[OP_BUTTONS, 0x00, 0x00, 0x01, 0x01]),
            RaceControllerMessage::Buttons {
                plus: true,
                minus: false,
            }
        );
    }

    #[test]
    fn zero_at_the_minus_offset_means_pressed() {
        assert_eq!(
            decode(&[OP_BUTTONS, 0x00, 0x01, 0x01, 0x00]),
            RaceControllerMessage::Buttons {
                plus: false,
                minus: true,
            }
        );
    }

    #[test]
    fn both_paddles_can_be_pressed() {
        assert_eq!(
            decode(&[OP_BUTTONS, 0x00, 0x00, 0x00, 0x00]),
            RaceControllerMessage::Buttons {
                plus: true,
                minus: true,
            }
        );
    }

    #[test]
    fn idle_and_unknown_are_distinct() {
        assert_eq!(decode(&[OP_IDLE]), RaceControllerMessage::Idle);
        assert_eq!(decode(&[0xFF]), RaceControllerMessage::Unknown);
        assert_eq!(decode(&[]), RaceControllerMessage::Unknown);
    }

    #[test]
    fn a_short_button_frame_reports_no_press() {
        assert_eq!(
            decode(&[OP_BUTTONS]),
            RaceControllerMessage::Buttons {
                plus: false,
                minus: false,
            }
        );
    }
}
