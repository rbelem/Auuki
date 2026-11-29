//! Observable behavior of the real recorder and the real FIT writer.

use auuki_fit::{
    begin, complete, decode, Activity, ActivityRecord, BaseType, DataMessage, DecodedFile,
    DecodedRecord, Effect, EventKind, Field, FileHeader, FitWriter, Recorder, Sample, Scalar,
    Service, Status, Timestamp, UploadStatus,
};

const GLOBAL_SESSION: u16 = 18;
const GLOBAL_LAP: u16 = 19;
const GLOBAL_RECORD: u16 = 20;
const GLOBAL_EVENT: u16 = 21;
const GLOBAL_HRV: u16 = 132;

fn t(secs: u32) -> Timestamp {
    Timestamp::from_wire(secs)
}

fn ride(power: u16) -> Sample {
    Sample {
        power,
        ..Sample::default()
    }
}

fn started(secs: u32) -> Recorder {
    let mut rec = Recorder::new();
    rec.apply(Effect::Started(t(secs)));
    rec
}

fn records_at(file: &DecodedFile, global: u16) -> Vec<&DecodedRecord> {
    file.records.iter().filter(|r| r.global == global).collect()
}

fn short_activity() -> Activity {
    let mut rec = started(0);
    rec.tick(t(1), ride(200));
    rec.apply(Effect::Stopped(t(2))).expect("stop")
}

#[test]
fn records_and_laps_follow_the_effects() {
    let mut rec = started(0);
    (1..=5).for_each(|second| rec.tick(t(second), ride(200)));
    rec.apply(Effect::Lap(t(5)));
    (6..=8).for_each(|second| rec.tick(t(second), ride(250)));
    let activity = rec.apply(Effect::Stopped(t(8))).expect("stop");

    let file = decode(&activity.encode()).unwrap();
    assert_eq!(records_at(&file, GLOBAL_RECORD).len(), 8);
    let laps = records_at(&file, GLOBAL_LAP);
    assert_eq!(laps.len(), 2);
    assert_eq!(laps[0].u32(2), Some(0)); // start_time
    assert_eq!(laps[0].u32(253), Some(5)); // timestamp
    assert_eq!(laps[0].u32(7), Some(5_000)); // total_elapsed_time in ms
    assert_eq!(laps[1].u32(2), Some(5));
    assert_eq!(laps[1].u32(253), Some(8));
}

#[test]
fn stop_orders_the_event_before_the_lap_for_every_recording() {
    let mut rec = started(0);
    rec.tick(t(1), ride(200));
    rec.apply(Effect::Lap(t(2)));
    let first = rec.apply(Effect::Stopped(t(3))).expect("first activity");

    let mut rec = started(10);
    rec.tick(t(11), ride(210));
    let second = rec.apply(Effect::Stopped(t(12))).expect("second activity");

    // ac0ec21: the stop event and the final lap are both present and ordered.
    let last_event = first.events().last().copied().expect("stop event");
    assert_eq!(last_event.kind, EventKind::Stop);
    assert_eq!(last_event.at, t(3));
    assert_eq!(first.events().len(), 2);
    assert_eq!(first.laps().len(), 2);
    assert_eq!(first.laps().last().unwrap().end, t(3));
    assert!(first.invariants_hold());

    // The next recording starts clean.
    assert_eq!(second.start(), t(10));
    assert_eq!(second.samples().len(), 1);
    assert_eq!(second.laps().len(), 1);

    let file = decode(&second.encode()).unwrap();
    assert_eq!(records_at(&file, GLOBAL_EVENT).len(), 2);
    assert_eq!(records_at(&file, GLOBAL_LAP).len(), 1);
}

#[test]
fn a_skipped_lap_keeps_its_samples_and_adds_no_duplicate() {
    let mut rec = started(0);
    rec.tick(t(1), ride(100));
    rec.tick(t(2), ride(300));
    rec.apply(Effect::Lap(t(2))); // closes 0..=2 with both samples
    rec.tick(t(2), ride(400)); // still second 2, after the lap
    rec.apply(Effect::Lap(t(2))); // zero seconds: nothing to close
    rec.tick(t(3), ride(500));
    let activity = rec.apply(Effect::Stopped(t(3))).expect("stop");

    assert_eq!(activity.laps().len(), 2);
    assert_eq!(activity.laps()[1].start, t(2));
    assert_eq!(activity.laps()[1].samples, 2);
    assert_eq!(activity.laps().iter().map(|l| l.samples).sum::<u32>(), 4);
    assert!(activity.invariants_hold());
}

#[test]
fn hrv_padding_is_the_invalid_sentinel() {
    let mut rec = started(0);
    let mut sample = ride(200);
    sample.hrv = vec![882, 906];
    rec.tick(t(1), sample);
    let activity = rec.apply(Effect::Stopped(t(1))).expect("stop");

    let file = decode(&activity.encode()).unwrap();
    let hrv = &records_at(&file, GLOBAL_HRV)[0];
    let expected = [0x72, 0x03, 0x8A, 0x03, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    assert_eq!(hrv.raw(0), Some(expected.as_slice()));
}

#[test]
fn elapsed_and_timer_are_seconds_and_pauses_are_excluded() {
    let mut rec = started(0);
    rec.tick(t(50), ride(200));
    rec.apply(Effect::Paused(t(100)));
    rec.tick(t(150), ride(200)); // paused: ignored
    rec.apply(Effect::Resumed(t(200)));
    rec.tick(t(250), ride(200));
    let activity = rec.apply(Effect::Stopped(t(300))).expect("stop");

    assert_eq!(activity.samples().len(), 2);
    assert_eq!(activity.total_elapsed(), 300);
    assert_eq!(activity.total_timer(), 200);

    let file = decode(&activity.encode()).unwrap();
    let session = &records_at(&file, GLOBAL_SESSION)[0];
    assert_eq!(session.u32(7), Some(300_000));
    assert_eq!(session.u32(8), Some(200_000));
}

#[test]
fn header_and_file_checksums_are_valid() {
    let bytes = short_activity().encode();
    assert!(FileHeader::verify(&bytes).is_ok());
    let header_crc = u16::from_le_bytes([bytes[12], bytes[13]]);
    assert_eq!(header_crc, auuki_fit::crc::checksum(&bytes[..12]));

    let mut damaged = bytes;
    damaged[20] ^= 0xFF;
    assert!(FileHeader::verify(&damaged).is_err());
}

#[test]
fn unknown_global_messages_and_developer_fields_decode() {
    let message = DataMessage {
        global: 9999,
        local: 0,
        fields: vec![
            Field::scalar(0, BaseType::U32, Some(Scalar::U32(7))),
            Field::developer_scalar(1, BaseType::U16, Some(Scalar::U16(9))),
        ],
    };
    let mut writer = FitWriter::new();
    writer.push_definition(&message);
    writer.push(&message);

    let decoded = decode(&writer.finish()).expect("unknown messages must not abort the parse");
    assert_eq!(decoded.records.len(), 1);
    let record = &decoded.records[0];
    assert_eq!(record.global, 9999);
    assert_eq!(record.u32(0), Some(7));
    assert_eq!(record.standard_field_count(), 1);
    assert_eq!(record.developer_field_count(), 1);
}

#[test]
fn upload_status_lands_on_the_current_record() {
    let status = UploadStatus {
        strava: Status::Success,
        ..UploadStatus::default()
    };
    let stored = |version| ActivityRecord {
        id: 1,
        version,
        status,
    };

    let state = begin(&stored(3), Service::Intervals);

    // An edit landed while the upload was in flight.
    let written = complete(&stored(4), state, true).expect("current record is not stale");
    assert_eq!(written.version, 4);
    assert_eq!(written.status.intervals, Status::Success);
    assert_eq!(written.status.strava, Status::Success);

    assert!(complete(&stored(2), state, true).is_err());
}
