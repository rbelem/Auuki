//! The 13-byte acknowledged-data envelope used by FEC over BLE.
//!
//! `A4 09 4F 05 <8 payload bytes> <xor of the first 12 bytes>`, from
//! `src/ble/fec/message.js`. The channel byte is not validated on receive: the
//! reference ignores it, and vendors differ on what they advertise.

use crate::DecodeError;

pub const SYNC: u8 = 0xA4;
pub const LENGTH: u8 = 0x09;
pub const ID: u8 = 0x4F;
pub const CHANNEL: u8 = 0x05;
pub const FRAME_LEN: usize = 13;
pub const PAYLOAD_LEN: usize = 8;

/// Wrap eight payload bytes in the envelope and append the checksum.
pub fn wrap(payload: [u8; PAYLOAD_LEN]) -> [u8; FRAME_LEN] {
    let mut frame = [0u8; FRAME_LEN];
    frame[0] = SYNC;
    frame[1] = LENGTH;
    frame[2] = ID;
    frame[3] = CHANNEL;
    frame[4..12].copy_from_slice(&payload);
    frame[12] = checksum(&frame[..12]);
    frame
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, byte| acc ^ byte)
}

/// A decoded FEC frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FecMessage {
    /// Data page 25, trainer specific data.
    TrainerData(TrainerData),
    /// Data page 71, command status: the trainer acknowledged a write.
    CommandStatus(CommandStatus),
}

/// Data page 25. Power is a 12-bit field; status is the high nibble.
///
/// Accumulated power is a trainer-internal counter (it is not the ride's
/// energy), so it is consumed to keep the page aligned and deliberately dropped.
/// The service derives energy from resolved power and moving time (ticket #36).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainerData {
    pub event_count: u8,
    pub cadence_rpm: u8,
    pub power_w: u16,
    pub status: u8,
}

/// Data page 71.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandStatus {
    pub last_command_id: u8,
    pub sequence_number: u8,
    pub status: u8,
    pub data: [u8; 4],
}

pub fn decode(frame: &[u8]) -> Result<FecMessage, DecodeError> {
    if frame.len() < FRAME_LEN || frame[0] != SYNC || frame[2] != ID {
        return Err(DecodeError::BadHeader);
    }
    let expected = checksum(&frame[..12]);
    if frame[12] != expected {
        return Err(DecodeError::BadChecksum {
            expected,
            found: frame[12],
        });
    }
    let payload = &frame[4..12];
    match payload[0] {
        25 => Ok(FecMessage::TrainerData(TrainerData {
            event_count: payload[1],
            cadence_rpm: payload[2],
            // payload[3..5] carries accumulated power; it is skipped.
            power_w: u16::from_le_bytes([payload[5], payload[6]]) & 0x0FFF,
            status: payload[6] >> 4,
        })),
        71 => Ok(FecMessage::CommandStatus(CommandStatus {
            last_command_id: payload[1],
            sequence_number: payload[2],
            status: payload[3],
            data: [payload[4], payload[5], payload[6], payload[7]],
        })),
        other => Err(DecodeError::UnknownDataPage(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trainer_data_frame_decodes_power_cadence_and_status() {
        // page 25, event 1, 90 rpm, accumulated 1000, power 200, status 3.
        let payload = [25, 1, 90, 0xE8, 0x03, 200, 0x30, 0];
        let frame = wrap(payload);
        assert_eq!(
            decode(&frame),
            Ok(FecMessage::TrainerData(TrainerData {
                event_count: 1,
                cadence_rpm: 90,
                power_w: 200,
                status: 3,
            }))
        );
    }

    #[test]
    fn a_power_value_above_twelve_bits_does_not_leak_into_power() {
        // 0xF0 in the high nibble is status, the low 12 bits are 0x0C8.
        let payload = [25, 0, 0, 0, 0, 0xC8, 0xF0, 0];
        let Ok(FecMessage::TrainerData(data)) = decode(&wrap(payload)) else {
            panic!("trainer data");
        };
        assert_eq!(data.power_w, 200);
        assert_eq!(data.status, 15);
    }

    #[test]
    fn a_command_status_frame_decodes() {
        let payload = [71, 49, 7, 1, 1, 2, 3, 4];
        assert_eq!(
            decode(&wrap(payload)),
            Ok(FecMessage::CommandStatus(CommandStatus {
                last_command_id: 49,
                sequence_number: 7,
                status: 1,
                data: [1, 2, 3, 4],
            }))
        );
    }

    #[test]
    fn a_corrupt_frame_is_rejected() {
        let mut frame = wrap([25, 0, 0, 0, 0, 0, 0, 0]);
        frame[12] ^= 0xFF;
        assert!(matches!(
            decode(&frame),
            Err(DecodeError::BadChecksum { .. })
        ));
        assert_eq!(decode(&[0x00; 13]), Err(DecodeError::BadHeader));
        assert_eq!(decode(&[SYNC, LENGTH, ID]), Err(DecodeError::BadHeader));
    }
}
