//! The 14-byte FIT file header and the file-level integrity check.
//!
//! The header carries its own CRC over its first 12 bytes, and the file ends
//! with a CRC over everything before it. Commit ef8c8fa had two bugs here: the
//! checksum loop excluded the last byte, and the header CRC was never
//! recomputed after dataSize was patched. Both are now a single operation in
//! [FileHeader::verify] and [super::FitWriter::finish].

use crate::crc;

pub const HEADER_LEN: usize = 14;
pub const CRC_LEN: usize = 2;
pub const PROTOCOL_VERSION: u8 = 0x20;
pub const PROFILE_VERSION: u16 = 2140;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderError {
    TooShort,
    MissingFitSignature,
    DataSizeMismatch { header: u32, actual: usize },
    BadHeaderCrc { found: u16, computed: u16 },
    BadFileCrc { found: u16, computed: u16 },
}

/// The encoded file header. data_size is the length of the data section only,
/// so the total file is HEADER_LEN + data_size + CRC_LEN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHeader {
    pub protocol: u8,
    pub profile: u16,
    pub data_size: u32,
}

impl Default for FileHeader {
    fn default() -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            profile: PROFILE_VERSION,
            data_size: 0,
        }
    }
}

impl FileHeader {
    /// Encode the header, including its own CRC over bytes 0..=11.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut bytes = [0u8; HEADER_LEN];
        bytes[0] = HEADER_LEN as u8;
        bytes[1] = self.protocol;
        bytes[2..4].copy_from_slice(&self.profile.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.data_size.to_le_bytes());
        bytes[8..12].copy_from_slice(b".FIT");
        let header_crc = crc::checksum(&bytes[..12]);
        bytes[12..14].copy_from_slice(&header_crc.to_le_bytes());
        bytes
    }

    /// Check the header CRC, the declared data size, and the trailing file CRC.
    pub fn verify(file: &[u8]) -> Result<(), HeaderError> {
        if file.len() < HEADER_LEN + CRC_LEN {
            return Err(HeaderError::TooShort);
        }
        if &file[8..12] != b".FIT" {
            return Err(HeaderError::MissingFitSignature);
        }

        let data_size = u32::from_le_bytes([file[4], file[5], file[6], file[7]]);
        let actual = file.len() - HEADER_LEN - CRC_LEN;
        if data_size as usize != actual {
            return Err(HeaderError::DataSizeMismatch {
                header: data_size,
                actual,
            });
        }

        // The header CRC covers bytes 0..=11, including the dataSize it guards.
        let found = u16::from_le_bytes([file[12], file[13]]);
        let computed = crc::checksum(&file[..12]);
        if found != computed {
            return Err(HeaderError::BadHeaderCrc { found, computed });
        }

        // The file CRC covers every byte before the trailing two.
        let end = file.len() - CRC_LEN;
        let found = u16::from_le_bytes([file[end], file[end + 1]]);
        let computed = crc::checksum(&file[..end]);
        if found != computed {
            return Err(HeaderError::BadFileCrc { found, computed });
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;

    // The legacy app's minimal activity fixture from test/fit/min-fit.test.js.
    // Only its header checksum bytes were stale, so they are corrected here to
    // 56378. The file checksum, 2034, is the fixture's own value and verifies
    // against the corrected header, so this is a cross-implementation check.
    const GOLDEN: &[u8] = &[
        14, 32, 92, 8, 52, 0, 0, 0, 46, 70, 73, 84, 58, 220, // header
        64, 0, 0, 0, 0, 5, 4, 4, 134, 1, 2, 132, 2, 2, 132, 5, 2, 132, 0, 1, 0, // file_id def
        0, 138, 26, 40, 59, 4, 1, 0, 0, 0, 0, 4, // file_id data
        65, 0, 0, 20, 0, 2, 253, 4, 134, 7, 2, 132, // record def
        1, 138, 26, 40, 59, 44, 1, // record data
        242, 7, // file crc, unchanged from the fixture
    ];

    #[test]
    fn verifies_an_activity_the_legacy_app_encoded() {
        assert!(FileHeader::verify(GOLDEN).is_ok());
    }

    #[test]
    fn decodes_an_activity_the_legacy_app_encoded() {
        let file = decode::decode(GOLDEN).expect("legacy activity decodes");
        assert_eq!(file.records.len(), 2);
        assert_eq!(file.records[0].global, 0); // file_id
        assert_eq!(file.records[1].global, 20); // record
        assert_eq!(file.records[1].u32(253), Some(992_483_978)); // timestamp
        assert_eq!(file.records[1].u16(7), Some(300)); // power
    }
}
