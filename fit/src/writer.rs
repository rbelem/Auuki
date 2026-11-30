//! FIT file assembly: definition messages, data messages, header and CRC.
//!
//! The writer owns the file layout so callers only hand it typed messages. A
//! local message type is defined once, by the first message that uses it, and
//! later messages of the same type reuse that definition.

use crate::crc;
use crate::header::{FileHeader, HEADER_LEN};
use crate::value::DataMessage;

pub const MAX_LOCAL_TYPES: usize = 16;

#[derive(Debug, Default)]
pub struct FitWriter {
    bytes: Vec<u8>,
    /// Global message number defined for each local slot, if any.
    defined: [Option<u16>; MAX_LOCAL_TYPES],
}

impl FitWriter {
    pub fn new() -> Self {
        Self {
            bytes: vec![0; HEADER_LEN],
            defined: [None; MAX_LOCAL_TYPES],
        }
    }

    /// Write a definition for the message if its local type is new, then the
    /// data record.
    pub fn push(&mut self, message: &DataMessage) {
        let local = usize::from(message.local);
        match self.defined[local] {
            None => {
                self.write_definition(message);
                self.defined[local] = Some(message.global);
            }
            Some(global) => debug_assert_eq!(
                global, message.global,
                "local type {} reused for a different global message",
                local
            ),
        }
        self.write_data(message);
    }

    /// Force a definition, for messages the encoder does not own.
    pub fn push_definition(&mut self, message: &DataMessage) {
        self.write_definition(message);
        self.defined[usize::from(message.local)] = Some(message.global);
    }

    /// Close the file: patch dataSize, recompute the header CRC, append the
    /// file CRC.
    pub fn finish(mut self) -> Vec<u8> {
        let data_size = (self.bytes.len() - HEADER_LEN) as u32;
        let header = FileHeader {
            data_size,
            ..FileHeader::default()
        };
        self.bytes[..HEADER_LEN].copy_from_slice(&header.encode());

        let checksum = crc::checksum(&self.bytes);
        self.bytes.extend_from_slice(&checksum.to_le_bytes());
        self.bytes
    }

    fn write_definition(&mut self, message: &DataMessage) {
        let developer_count = message.fields.iter().filter(|f| f.developer).count();
        let standard_count = message.fields.len() - developer_count;

        // Normal definition header; bit 5 announces a developer-field section.
        let mut header = 0x40 | (message.local & 0x0F);
        if developer_count > 0 {
            header |= 0x20;
        }
        self.bytes.push(header);
        self.bytes.push(0); // reserved
        self.bytes.push(0); // architecture: 0 = little-endian
        self.bytes.extend_from_slice(&message.global.to_le_bytes());
        self.bytes.push(standard_count as u8);

        for field in message.fields.iter().filter(|f| !f.developer) {
            self.bytes.push(field.number);
            self.bytes.push(field.size());
            self.bytes.push(field.base.code());
        }

        if developer_count > 0 {
            self.bytes.push(developer_count as u8);
            for field in message.fields.iter().filter(|f| f.developer) {
                self.bytes.push(field.number);
                self.bytes.push(field.size());
                self.bytes.push(0); // developer data index
            }
        }
    }

    fn write_data(&mut self, message: &DataMessage) {
        self.bytes.push(message.local & 0x0F);
        for field in &message.fields {
            if let Some(raw) = &field.raw {
                self.bytes.extend_from_slice(raw);
                continue;
            }
            for slot in &field.slots {
                match slot {
                    Some(scalar) => scalar.append_to(&mut self.bytes),
                    None => self.bytes.extend_from_slice(field.base.invalid_bytes()),
                }
            }
        }
    }
}
