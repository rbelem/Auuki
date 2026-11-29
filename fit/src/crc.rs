//! Garmin's table-driven CRC-16, the checksum used by both the FIT file header
//! and the trailing file CRC.

const TABLE: [u16; 16] = [
    0x0000, 0xCC01, 0xD801, 0x1400, 0xF001, 0x3C00, 0x2800, 0xE401, 0xA001, 0x6C00, 0x7800, 0xB401,
    0x5000, 0x9C01, 0x8801, 0x4400,
];

/// Checksum of every byte in the slice, starting from zero.
pub fn checksum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, byte| update(crc, *byte))
}

/// Append one byte to a running checksum.
pub fn update(mut crc: u16, byte: u8) -> u16 {
    let mut tmp = TABLE[(crc & 0xF) as usize];
    crc = (crc >> 4) & 0x0FFF;
    crc ^= tmp ^ TABLE[(byte & 0xF) as usize];
    tmp = TABLE[(crc & 0xF) as usize];
    crc = (crc >> 4) & 0x0FFF;
    crc ^= tmp ^ TABLE[((byte >> 4) & 0xF) as usize];
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Header CRCs from the legacy web app's fixtures, so these check this
    /// implementation against another one rather than against itself.
    /// test/fit/min-fit.test.js: dataSize 39, stored CRC 123, 197.
    /// test/fit/hrv-data.js: dataSize 383, stored CRC 111, 159.
    #[test]
    fn header_checksums_match_the_legacy_app_fixtures() {
        let minimal = [14, 32, 92, 8, 39, 0, 0, 0, 46, 70, 73, 84];
        assert_eq!(checksum(&minimal), 50555);

        let hrv = [14, 32, 92, 8, 127, 1, 0, 0, 46, 70, 73, 84];
        assert_eq!(checksum(&hrv), 40815);
    }
}
