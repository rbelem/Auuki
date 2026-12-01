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

/// Decrypt and decode one Race Controller notification.
///
/// A frame that fails authentication reports Unknown instead of guessing:
/// AES-CCM cannot tell a wrong key from a damaged frame.
pub fn decode_encrypted(
    session: &crate::rcs_crypto::Session,
    frame: &[u8],
) -> RaceControllerMessage {
    match session.decrypt(frame) {
        Ok(plain) => decode(&plain),
        Err(_) => RaceControllerMessage::Unknown,
    }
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

    #[test]
    fn an_encrypted_idle_and_button_frame_decode_through_the_session() {
        use crate::rcs_crypto::{Handshake, GENERIC_TEST_KEY};
        let app = Handshake::with_secret(&GENERIC_TEST_KEY).expect("app");
        let device = Handshake::with_secret(&[0x24; 32]).expect("device");
        let mut response = b"RideOn".to_vec();
        response.extend_from_slice(&[0x00, 0x09]);
        response.extend_from_slice(device.public_key());
        let session = app.finish(&response).expect("session");

        let idle = "00000000a8c18f2da8";
        let buttons = "07000000c3d54575d6f59f0c0c";
        let hex = |text: &str| {
            (0..text.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
                .collect::<Vec<u8>>()
        };
        assert_eq!(
            decode_encrypted(&session, &hex(idle)),
            RaceControllerMessage::Idle
        );
        assert_eq!(
            decode_encrypted(&session, &hex(buttons)),
            RaceControllerMessage::Buttons {
                plus: true,
                minus: false,
            }
        );
        let mut tampered = hex(buttons);
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert_eq!(
            decode_encrypted(&session, &tampered),
            RaceControllerMessage::Unknown
        );
    }
}
