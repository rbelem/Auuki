//! Semantic primitives and the wire-level value model.
//!
//! Two rules keep the codec honest:
//!
//! * Seconds and milliseconds are different types. Commit 155ad5a computed a
//!   duration as a raw float division and wrote 0 for a non-zero lap; here
//!   [Timestamp::secs_until] returns whole seconds and [Millis] is the only
//!   thing that converts them for the wire.
//! * An absent value is [None], never a magic number. The writer turns None
//!   into the base type's invalid sentinel, so commit d3d2503 (HRV padded with
//!   0xFFFF) is stated at the call site instead of hidden in a scale helper.

/// Seconds between 1970-01-01 and the FIT epoch, 1989-12-31T00:00:00Z.
pub const GARMIN_EPOCH_UNIX_SECS: i64 = 631_065_600;

use serde::{Deserialize, Serialize};

/// A FIT date_time: whole seconds since the FIT epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Timestamp(u32);

impl Timestamp {
    pub const fn from_wire(secs: u32) -> Self {
        Self(secs)
    }

    pub fn from_unix(secs: i64) -> Self {
        Self(secs.saturating_sub(GARMIN_EPOCH_UNIX_SECS).max(0) as u32)
    }

    pub const fn wire(self) -> u32 {
        self.0
    }

    pub fn unix(self) -> i64 {
        i64::from(self.0) + GARMIN_EPOCH_UNIX_SECS
    }

    /// Whole seconds from self to later, clamped at zero.
    ///
    /// Not an absolute value and not a float division. A span that runs
    /// backwards is 0 because FIT has no negative durations, not because the
    /// magnitude happens to be small.
    pub fn secs_until(self, later: Timestamp) -> u32 {
        later.0.saturating_sub(self.0)
    }

    pub fn plus(self, secs: u32) -> Timestamp {
        Timestamp(self.0.saturating_add(secs))
    }
}

/// A duration in the unit the FIT profile puts on the wire for
/// total_elapsed_time and total_timer_time: milliseconds.
///
/// Keeping this a separate type is what stops a seconds value reaching a
/// millisecond field. Commit 155ad5a fixed exactly that mismatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Millis(u32);

impl Millis {
    pub fn from_secs(secs: u32) -> Self {
        Self(secs.saturating_mul(1000))
    }

    pub const fn from_millis(ms: u32) -> Self {
        Self(ms)
    }

    pub const fn wire(self) -> u32 {
        self.0
    }
}

/// FIT base types this writer emits. The discriminant is the byte written into
/// a definition message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BaseType {
    Enum = 0x00,
    U8 = 0x02,
    /// A NUL-terminated UTF-8 string. Its size comes from [Field::bytes], not
    /// from the base type.
    String = 0x07,
    U16 = 0x84,
    U32 = 0x86,
    U32z = 0x8C,
    I16 = 0x83,
    I32 = 0x85,
}

impl BaseType {
    pub const fn code(self) -> u8 {
        self as u8
    }

    pub const fn size(self) -> usize {
        match self {
            BaseType::Enum | BaseType::U8 | BaseType::String => 1,
            BaseType::U16 | BaseType::I16 => 2,
            BaseType::U32 | BaseType::U32z | BaseType::I32 => 4,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0x00 => Some(BaseType::Enum),
            0x02 => Some(BaseType::U8),
            0x07 => Some(BaseType::String),
            0x83 => Some(BaseType::I16),
            0x84 => Some(BaseType::U16),
            0x85 => Some(BaseType::I32),
            0x86 => Some(BaseType::U32),
            0x8C => Some(BaseType::U32z),
            _ => None,
        }
    }

    /// Bytes written for an absent slot. The uint*z types use zero; every other
    /// type uses its all-ones sentinel from the FIT profile.
    pub fn invalid_bytes(self) -> &'static [u8] {
        match self {
            BaseType::Enum | BaseType::U8 => &[0xFF],
            BaseType::String => &[0x00],
            BaseType::U16 => &[0xFF, 0xFF],
            BaseType::U32 | BaseType::I32 => &[0xFF, 0xFF, 0xFF, 0xFF],
            BaseType::U32z => &[0x00, 0x00, 0x00, 0x00],
            BaseType::I16 => &[0xFF, 0x7F],
        }
    }
}

/// One typed wire value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    Enum(u8),
    U8(u8),
    U16(u16),
    U32(u32),
    U32z(u32),
    I16(i16),
    I32(i32),
}

impl Scalar {
    pub const fn width(self) -> usize {
        match self {
            Scalar::Enum(_) | Scalar::U8(_) => 1,
            Scalar::U16(_) | Scalar::I16(_) => 2,
            Scalar::U32(_) | Scalar::U32z(_) | Scalar::I32(_) => 4,
        }
    }

    pub fn append_to(self, out: &mut Vec<u8>) {
        match self {
            Scalar::Enum(v) | Scalar::U8(v) => out.push(v),
            Scalar::U16(v) => out.extend_from_slice(&v.to_le_bytes()),
            Scalar::U32(v) | Scalar::U32z(v) => out.extend_from_slice(&v.to_le_bytes()),
            Scalar::I16(v) => out.extend_from_slice(&v.to_le_bytes()),
            Scalar::I32(v) => out.extend_from_slice(&v.to_le_bytes()),
        }
    }
}

/// One field of a data message. Slots holds one entry per base-type-sized
/// slot, so arrays (the HRV time field is five uint16 values) and scalars share
/// a shape. A None slot becomes the invalid sentinel on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub number: u8,
    pub base: BaseType,
    pub slots: Vec<Option<Scalar>>,
    /// Raw bytes for a string or byte field, whose size the base type cannot
    /// express. When set, [Field::slots] is empty.
    pub raw: Option<Vec<u8>>,
    /// A developer field is declared after the standard fields and carries a
    /// developer data index instead of a base type in its definition.
    pub developer: bool,
}

impl Field {
    pub fn scalar(number: u8, base: BaseType, value: Option<Scalar>) -> Self {
        if let Some(scalar) = value {
            debug_assert_eq!(scalar.width(), base.size());
        }
        Self {
            number,
            base,
            slots: vec![value],
            raw: None,
            developer: false,
        }
    }

    pub fn array(number: u8, base: BaseType, slots: Vec<Option<Scalar>>) -> Self {
        Self {
            number,
            base,
            slots,
            raw: None,
            developer: false,
        }
    }

    /// A field whose bytes are written as given: a FIT string (terminated with
    /// NUL by the caller) or an opaque byte array.
    pub fn bytes(number: u8, base: BaseType, bytes: Vec<u8>) -> Self {
        Self {
            number,
            base,
            slots: Vec::new(),
            raw: Some(bytes),
            developer: false,
        }
    }

    pub fn developer_scalar(number: u8, base: BaseType, value: Option<Scalar>) -> Self {
        Self {
            developer: true,
            ..Self::scalar(number, base, value)
        }
    }

    /// Field size in bytes, as written into the definition message.
    pub fn size(&self) -> u8 {
        match &self.raw {
            Some(bytes) => bytes.len() as u8,
            None => (self.slots.len() * self.base.size()) as u8,
        }
    }
}

/// A local message: one global message number plus the fields for one
/// definition. The definition is implied by the fields, so a data message
/// cannot disagree with its own declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataMessage {
    pub global: u16,
    pub local: u8,
    pub fields: Vec<Field>,
}
