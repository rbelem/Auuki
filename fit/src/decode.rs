//! Minimal FIT reader.
//!
//! It exists so tests can assert what a real consumer sees: message counts,
//! lap boundaries, and raw field bytes. It also encodes the ac34828 lesson:
//! unknown global message numbers and developer-field definitions are carried
//! through instead of aborting the parse.

use crate::header::{FileHeader, HeaderError, CRC_LEN, HEADER_LEN};

const MAX_LOCAL_TYPES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    NotEnoughBytes,
    UnknownLocalType(u8),
    BadFile(HeaderError),
}

#[derive(Clone, Debug)]
struct FieldLayout {
    number: u8,
    offset: usize,
    size: usize,
    developer: bool,
}

#[derive(Clone, Debug)]
struct Definition {
    global: u16,
    layout: Vec<FieldLayout>,
    data_len: usize,
}

impl Definition {
    /// The layout and length a compressed-timestamp record uses. The header omits
    /// the timestamp field, so its bytes and the offset shift that follow it are
    /// removed. A definition without a timestamp is used unchanged.
    fn compressed(&self) -> (Vec<FieldLayout>, usize) {
        let mut layout = Vec::with_capacity(self.layout.len());
        let mut removed = 0usize;
        for field in &self.layout {
            if !field.developer && field.number == 253 {
                removed = field.size;
                continue;
            }
            let mut field = field.clone();
            field.offset = field.offset.saturating_sub(removed);
            layout.push(field);
        }
        (layout, self.data_len.saturating_sub(removed))
    }
}

/// One decoded data message: its global number, its raw field bytes, and where
/// each field sits.
#[derive(Clone, Debug)]
pub struct DecodedRecord {
    pub global: u16,
    data: Vec<u8>,
    layout: Vec<FieldLayout>,
}

impl DecodedRecord {
    /// Raw bytes of a standard field.
    pub fn raw(&self, number: u8) -> Option<&[u8]> {
        self.layout
            .iter()
            .find(|f| !f.developer && f.number == number)
            .and_then(|f| self.data.get(f.offset..f.offset + f.size))
    }

    /// Raw bytes of a developer field, which shares no numbering with the
    /// standard fields.
    pub fn developer_raw(&self, number: u8) -> Option<&[u8]> {
        self.layout
            .iter()
            .find(|f| f.developer && f.number == number)
            .and_then(|f| self.data.get(f.offset..f.offset + f.size))
    }

    /// A standard string field, decoded up to its NUL terminator.
    pub fn string(&self, number: u8) -> Option<String> {
        let raw = self.raw(number)?;
        let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
        std::str::from_utf8(&raw[..end])
            .ok()
            .map(str::to_owned)
            .filter(|value| !value.is_empty())
    }

    pub fn u16(&self, number: u8) -> Option<u16> {
        let raw = self.raw(number)?;
        Some(u16::from_le_bytes([*raw.first()?, *raw.get(1)?]))
    }

    pub fn u32(&self, number: u8) -> Option<u32> {
        let raw = self.raw(number)?;
        Some(u32::from_le_bytes([
            *raw.first()?,
            *raw.get(1)?,
            *raw.get(2)?,
            *raw.get(3)?,
        ]))
    }

    pub fn standard_field_count(&self) -> usize {
        self.layout.iter().filter(|f| !f.developer).count()
    }

    pub fn developer_field_count(&self) -> usize {
        self.layout.iter().filter(|f| f.developer).count()
    }
}

#[derive(Clone, Debug)]
pub struct DecodedFile {
    pub records: Vec<DecodedRecord>,
}

impl DecodedFile {
    pub fn count(&self, global: u16) -> usize {
        self.records.iter().filter(|r| r.global == global).count()
    }
}

pub fn decode(file: &[u8]) -> Result<DecodedFile, DecodeError> {
    FileHeader::verify(file).map_err(DecodeError::BadFile)?;

    let end = file.len() - CRC_LEN;
    let mut defs: [Option<Definition>; MAX_LOCAL_TYPES] = std::array::from_fn(|_| None);
    let mut records = Vec::new();
    let mut i = HEADER_LEN;

    while i < end {
        let header = *file.get(i).ok_or(DecodeError::NotEnoughBytes)?;
        i += 1;

        // A compressed-timestamp header names a 2-bit local type and a 5-bit
        // timestamp offset. The record omits the timestamp field itself, which
        // this reader does not need: a course only reads distance and altitude.
        if header & 0x80 != 0 {
            let local = usize::from((header >> 5) & 0x03);
            let definition = defs[local]
                .as_ref()
                .ok_or(DecodeError::UnknownLocalType(local as u8))?;
            let (layout, data_len) = definition.compressed();
            let next = i + data_len;
            if next > end {
                return Err(DecodeError::NotEnoughBytes);
            }
            records.push(DecodedRecord {
                global: definition.global,
                data: file[i..next].to_vec(),
                layout,
            });
            i = next;
            continue;
        }

        if header & 0x40 != 0 {
            let (definition, next) = read_definition(file, i, header)?;
            defs[usize::from(header & 0x0F)] = Some(definition);
            i = next;
        } else {
            let local = header & 0x0F;
            let definition = defs[usize::from(local)]
                .as_ref()
                .ok_or(DecodeError::UnknownLocalType(local))?;
            let next = i + definition.data_len;
            if next > end {
                return Err(DecodeError::NotEnoughBytes);
            }
            records.push(DecodedRecord {
                global: definition.global,
                data: file[i..next].to_vec(),
                layout: definition.layout.clone(),
            });
            i = next;
        }
    }

    Ok(DecodedFile { records })
}

fn read_definition(
    file: &[u8],
    start: usize,
    header: u8,
) -> Result<(Definition, usize), DecodeError> {
    let fields_are_big_endian = *file.get(start + 1).ok_or(DecodeError::NotEnoughBytes)? == 1;
    let global_lo = *file.get(start + 2).ok_or(DecodeError::NotEnoughBytes)?;
    let global_hi = *file.get(start + 3).ok_or(DecodeError::NotEnoughBytes)?;
    let global = if fields_are_big_endian {
        u16::from_be_bytes([global_lo, global_hi])
    } else {
        u16::from_le_bytes([global_lo, global_hi])
    };
    let field_count = *file.get(start + 4).ok_or(DecodeError::NotEnoughBytes)?;

    let mut i = start + 5;
    let mut offset = 0;
    let mut layout = Vec::new();
    for _ in 0..field_count {
        let (field, next, size) = read_field_layout(file, i, offset, false)?;
        layout.push(field);
        offset += size;
        i = next;
    }

    if header & 0x20 != 0 {
        let developer_count = *file.get(i).ok_or(DecodeError::NotEnoughBytes)?;
        i += 1;
        for _ in 0..developer_count {
            let (field, next, size) = read_field_layout(file, i, offset, true)?;
            layout.push(field);
            offset += size;
            i = next;
        }
    }

    Ok((
        Definition {
            global,
            layout,
            data_len: offset,
        },
        i,
    ))
}

/// One three-byte field definition: number, size, and either a base type or a
/// developer data index.
fn read_field_layout(
    file: &[u8],
    at: usize,
    offset: usize,
    developer: bool,
) -> Result<(FieldLayout, usize, usize), DecodeError> {
    let number = *file.get(at).ok_or(DecodeError::NotEnoughBytes)?;
    let size = usize::from(*file.get(at + 1).ok_or(DecodeError::NotEnoughBytes)?);
    Ok((
        FieldLayout {
            number,
            offset,
            size,
            developer,
        },
        at + 3,
        size,
    ))
}
