//! Typed global messages the activity encoder emits.
//!
//! Field numbers, sizes and base types come from src/fit/profiles. Two
//! conversions are deliberate and explicit here:
//!
//! * A semantic value becomes a wire value in exactly one place, so a seconds
//!   value cannot silently land in a millisecond field (155ad5a).
//! * No sensor value is present without a real number. None is written as the
//!   base type's invalid sentinel (d3d2503).

use crate::recording::{EventKind, Lap, RecordSample, Summary, TimerEvent};
use crate::value::{BaseType, DataMessage, Field, Millis, Scalar, Timestamp};

pub const LOCAL_FILE_ID: u8 = 0;
pub const LOCAL_FILE_CREATOR: u8 = 1;
pub const LOCAL_EVENT: u8 = 2;
pub const LOCAL_RECORD: u8 = 3;
pub const LOCAL_HRV: u8 = 4;
pub const LOCAL_LAP: u8 = 5;
pub const LOCAL_SESSION: u8 = 6;
pub const LOCAL_ACTIVITY: u8 = 7;
pub const LOCAL_DEVELOPER_DATA_ID: u8 = 8;
pub const LOCAL_FIELD_DESCRIPTION: u8 = 9;

pub const GLOBAL_FILE_ID: u16 = 0;
pub const GLOBAL_FILE_CREATOR: u16 = 49;
pub const GLOBAL_EVENT: u16 = 21;
pub const GLOBAL_RECORD: u16 = 20;
pub const GLOBAL_HRV: u16 = 132;
pub const GLOBAL_LAP: u16 = 19;
pub const GLOBAL_SESSION: u16 = 18;
pub const GLOBAL_ACTIVITY: u16 = 34;
pub const GLOBAL_COURSE: u16 = 31;
pub const GLOBAL_FIELD_DESCRIPTION: u16 = 206;
pub const GLOBAL_DEVELOPER_DATA_ID: u16 = 207;

/// The hrv time field is five uint16 slots; unused slots are invalid.
pub const HRV_SLOTS: usize = 5;

const EVENT_TIMER: u8 = 0;
const EVENT_LAP: u8 = 9;
const EVENT_ACTIVITY: u8 = 26;
const EVENT_TYPE_START: u8 = 0;
const EVENT_TYPE_STOP: u8 = 1;
const FILE_TYPE_ACTIVITY: u8 = 4;
const SPORT_CYCLING: u8 = 2;
const SUB_SPORT_VIRTUAL_ACTIVITY: u8 = 58;
const ACTIVITY_MANUAL: u8 = 0;
const MANUFACTURER_GARMIN: u16 = 1;
const PRODUCT_EDGE_1030: u16 = 3570;
const SERIAL_NUMBER: u32 = 3_313_379_353;
const SOFTWARE_VERSION: u16 = 29;
/// FIT's "development" manufacturer, for a field this app defines itself.
const MANUFACTURER_DEVELOPMENT: u16 = 255;
/// The developer field number of skin temperature inside the record message.
pub const DEVELOPER_SKIN_TEMPERATURE: u8 = 0;
pub const DEVELOPER_DATA_INDEX: u8 = 0;
const BASE_TYPE_U16: u8 = 0x84;

fn u16_scaled(value: f64, scale: f64) -> u16 {
    (value * scale).round().clamp(0.0, f64::from(u16::MAX)) as u16
}

fn u32_scaled(value: f64, scale: f64) -> u32 {
    (value * scale).round().clamp(0.0, f64::from(u32::MAX)) as u32
}

fn i16_scaled(value: f64, scale: f64) -> i16 {
    (value * scale)
        .round()
        .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

fn u8_slot(value: Option<u8>) -> Option<Scalar> {
    value.map(Scalar::U8)
}

fn u16_slot(value: Option<u16>) -> Option<Scalar> {
    value.map(Scalar::U16)
}

pub fn file_id(time_created: Timestamp) -> DataMessage {
    DataMessage {
        global: GLOBAL_FILE_ID,
        local: LOCAL_FILE_ID,
        fields: vec![
            Field::scalar(4, BaseType::U32, Some(Scalar::U32(time_created.wire()))),
            Field::scalar(1, BaseType::U16, Some(Scalar::U16(MANUFACTURER_GARMIN))),
            Field::scalar(2, BaseType::U16, Some(Scalar::U16(PRODUCT_EDGE_1030))),
            Field::scalar(3, BaseType::U32z, Some(Scalar::U32z(SERIAL_NUMBER))),
            Field::scalar(5, BaseType::U16, Some(Scalar::U16(0))),
            Field::scalar(0, BaseType::Enum, Some(Scalar::Enum(FILE_TYPE_ACTIVITY))),
        ],
    }
}

pub fn file_creator() -> DataMessage {
    DataMessage {
        global: GLOBAL_FILE_CREATOR,
        local: LOCAL_FILE_CREATOR,
        fields: vec![Field::scalar(
            0,
            BaseType::U16,
            Some(Scalar::U16(SOFTWARE_VERSION)),
        )],
    }
}

pub fn event(event: TimerEvent) -> DataMessage {
    let event_type = match event.kind {
        EventKind::Start => EVENT_TYPE_START,
        EventKind::Stop => EVENT_TYPE_STOP,
    };
    DataMessage {
        global: GLOBAL_EVENT,
        local: LOCAL_EVENT,
        fields: vec![
            Field::scalar(253, BaseType::U32, Some(Scalar::U32(event.at.wire()))),
            Field::scalar(0, BaseType::Enum, Some(Scalar::Enum(EVENT_TIMER))),
            Field::scalar(1, BaseType::Enum, Some(Scalar::Enum(event_type))),
            Field::scalar(4, BaseType::U8, Some(Scalar::U8(0))), // event_group
        ],
    }
}

pub fn record(record: &RecordSample) -> DataMessage {
    let sample = &record.sample;
    DataMessage {
        global: GLOBAL_RECORD,
        local: LOCAL_RECORD,
        fields: vec![
            Field::scalar(253, BaseType::U32, Some(Scalar::U32(record.at.wire()))),
            Field::scalar(0, BaseType::I32, None), // position_lat
            Field::scalar(1, BaseType::I32, None), // position_long
            Field::scalar(
                2,
                BaseType::U16,
                sample
                    .altitude
                    .map(|m| Scalar::U16(u16_scaled(m + 500.0, 5.0))),
            ),
            Field::scalar(3, BaseType::U8, u8_slot(sample.heart_rate)),
            Field::scalar(4, BaseType::U8, u8_slot(sample.cadence)),
            Field::scalar(
                5,
                BaseType::U32,
                sample.distance.map(|m| Scalar::U32(u32_scaled(m, 100.0))),
            ),
            Field::scalar(
                6,
                BaseType::U16,
                sample.speed.map(|v| Scalar::U16(u16_scaled(v, 1000.0))),
            ),
            Field::scalar(7, BaseType::U16, Some(Scalar::U16(sample.power))),
            Field::scalar(
                9,
                BaseType::I16,
                sample.grade.map(|v| Scalar::I16(i16_scaled(v, 100.0))),
            ),
            Field::scalar(62, BaseType::U8, Some(Scalar::U8(0))), // device_index
            Field::scalar(
                54,
                BaseType::U16,
                sample
                    .total_hemoglobin_gdl
                    .map(|v| Scalar::U16(u16_scaled(v, 100.0))),
            ),
            Field::scalar(
                57,
                BaseType::U16,
                sample
                    .smo2_percent
                    .map(|v| Scalar::U16(u16_scaled(v, 10.0))),
            ),
            Field::scalar(
                139,
                BaseType::U16,
                sample
                    .core_temp_c
                    .map(|v| Scalar::U16(u16_scaled(v, 100.0))),
            ),
            // The FIT profile has no standard skin-temperature record field, so
            // this one is declared by field_description() below.
            Field::developer_scalar(
                DEVELOPER_SKIN_TEMPERATURE,
                BaseType::U16,
                sample
                    .skin_temp_c
                    .map(|v| Scalar::U16(u16_scaled(v, 100.0))),
            ),
        ],
    }
}

/// The developer-data identity the record's skin-temperature field belongs to.
pub fn developer_data_id() -> DataMessage {
    DataMessage {
        global: GLOBAL_DEVELOPER_DATA_ID,
        local: LOCAL_DEVELOPER_DATA_ID,
        fields: vec![
            Field::scalar(
                2,
                BaseType::U16,
                Some(Scalar::U16(MANUFACTURER_DEVELOPMENT)),
            ),
            Field::scalar(3, BaseType::U8, Some(Scalar::U8(DEVELOPER_DATA_INDEX))),
            Field::scalar(4, BaseType::U32, Some(Scalar::U32(1))),
        ],
    }
}

/// Describe the record's developer skin-temperature field: UINT16, scale 100,
/// unit C. Without this message a consumer would see an opaque developer field.
pub fn field_description() -> DataMessage {
    DataMessage {
        global: GLOBAL_FIELD_DESCRIPTION,
        local: LOCAL_FIELD_DESCRIPTION,
        fields: vec![
            Field::scalar(0, BaseType::U8, Some(Scalar::U8(DEVELOPER_DATA_INDEX))),
            Field::scalar(
                1,
                BaseType::U8,
                Some(Scalar::U8(DEVELOPER_SKIN_TEMPERATURE)),
            ),
            Field::scalar(2, BaseType::U8, Some(Scalar::U8(BASE_TYPE_U16))),
            field_string(3, "skin_temperature"),
            Field::scalar(6, BaseType::U8, Some(Scalar::U8(100))),
            field_string(8, "C"),
        ],
    }
}

/// A NUL-terminated FIT string field.
fn field_string(number: u8, value: &str) -> Field {
    let mut bytes = value.as_bytes().to_vec();
    bytes.push(0);
    Field::bytes(number, BaseType::String, bytes)
}

/// The hrv message for a record's R-R intervals, or None when it has none.
///
/// The field is a fixed five-slot array. Padding slots are None, which the
/// writer turns into 0xFFFF; commit d3d2503 was a padding value that the scale
/// helper then treated as a real measurement.
pub fn hrv(record: &RecordSample) -> Option<DataMessage> {
    if record.sample.hrv.is_empty() {
        return None;
    }
    let mut slots: Vec<Option<Scalar>> = record
        .sample
        .hrv
        .iter()
        .take(HRV_SLOTS)
        .map(|ms| Some(Scalar::U16(*ms)))
        .collect();
    slots.resize(HRV_SLOTS, None);

    Some(DataMessage {
        global: GLOBAL_HRV,
        local: LOCAL_HRV,
        fields: vec![Field::array(0, BaseType::U16, slots)],
    })
}

pub fn lap(lap: &Lap, index: u16) -> DataMessage {
    DataMessage {
        global: GLOBAL_LAP,
        local: LOCAL_LAP,
        fields: vec![
            Field::scalar(253, BaseType::U32, Some(Scalar::U32(lap.end.wire()))),
            Field::scalar(2, BaseType::U32, Some(Scalar::U32(lap.start.wire()))),
            Field::scalar(
                7,
                BaseType::U32,
                Some(Scalar::U32(Millis::from_secs(lap.elapsed()).wire())),
            ),
            Field::scalar(
                8,
                BaseType::U32,
                Some(Scalar::U32(Millis::from_secs(lap.timer).wire())),
            ),
            Field::scalar(254, BaseType::U16, Some(Scalar::U16(index))),
            Field::scalar(0, BaseType::Enum, Some(Scalar::Enum(EVENT_LAP))),
            Field::scalar(1, BaseType::Enum, Some(Scalar::Enum(EVENT_TYPE_STOP))),
        ],
    }
}

pub fn session(summary: &Summary) -> DataMessage {
    DataMessage {
        global: GLOBAL_SESSION,
        local: LOCAL_SESSION,
        fields: vec![
            Field::scalar(253, BaseType::U32, Some(Scalar::U32(summary.end.wire()))),
            Field::scalar(2, BaseType::U32, Some(Scalar::U32(summary.start.wire()))),
            Field::scalar(
                7,
                BaseType::U32,
                Some(Scalar::U32(Millis::from_secs(summary.elapsed).wire())),
            ),
            Field::scalar(
                8,
                BaseType::U32,
                Some(Scalar::U32(Millis::from_secs(summary.timer).wire())),
            ),
            Field::scalar(254, BaseType::U16, Some(Scalar::U16(0))),
            Field::scalar(5, BaseType::Enum, Some(Scalar::Enum(SPORT_CYCLING))),
            Field::scalar(
                6,
                BaseType::Enum,
                Some(Scalar::Enum(SUB_SPORT_VIRTUAL_ACTIVITY)),
            ),
            Field::scalar(
                9,
                BaseType::U32,
                summary.distance.map(|m| Scalar::U32(u32_scaled(m, 100.0))),
            ),
            Field::scalar(11, BaseType::U16, Some(Scalar::U16(summary.calories))),
            Field::scalar(
                14,
                BaseType::U16,
                summary
                    .avg_speed
                    .map(|v| Scalar::U16(u16_scaled(v, 1000.0))),
            ),
            Field::scalar(
                15,
                BaseType::U16,
                summary
                    .max_speed
                    .map(|v| Scalar::U16(u16_scaled(v, 1000.0))),
            ),
            Field::scalar(16, BaseType::U8, u8_slot(summary.avg_heart_rate)),
            Field::scalar(17, BaseType::U8, u8_slot(summary.max_heart_rate)),
            Field::scalar(18, BaseType::U8, u8_slot(summary.avg_cadence)),
            Field::scalar(19, BaseType::U8, u8_slot(summary.max_cadence)),
            Field::scalar(20, BaseType::U16, Some(Scalar::U16(summary.avg_power))),
            Field::scalar(21, BaseType::U16, Some(Scalar::U16(summary.max_power))),
            Field::scalar(25, BaseType::U16, Some(Scalar::U16(0))),
            Field::scalar(26, BaseType::U16, Some(Scalar::U16(summary.laps))),
            Field::scalar(45, BaseType::U16, u16_slot(summary.threshold_power)),
        ],
    }
}

pub fn activity(summary: &Summary) -> DataMessage {
    DataMessage {
        global: GLOBAL_ACTIVITY,
        local: LOCAL_ACTIVITY,
        fields: vec![
            Field::scalar(253, BaseType::U32, Some(Scalar::U32(summary.end.wire()))),
            Field::scalar(
                0,
                BaseType::U32,
                Some(Scalar::U32(Millis::from_secs(summary.timer).wire())),
            ),
            Field::scalar(1, BaseType::U16, Some(Scalar::U16(1))),
            Field::scalar(2, BaseType::Enum, Some(Scalar::Enum(ACTIVITY_MANUAL))),
            Field::scalar(3, BaseType::Enum, Some(Scalar::Enum(EVENT_ACTIVITY))),
            Field::scalar(4, BaseType::Enum, Some(Scalar::Enum(EVENT_TYPE_STOP))),
        ],
    }
}
