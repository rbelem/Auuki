//! Recording reducer behavior, moved out of the source file to keep it under
//! the 600-line guardrail.

use auuki_fit::messages::GLOBAL_SESSION;
use auuki_fit::{decode, lap_timer, EventKind, Recording, Sample, TimerEvent, Timestamp};

fn at(secs: u32) -> Timestamp {
    Timestamp::from_wire(secs)
}

/// Pausing then stopping records one stop event, and the final lap still
/// closes at the stop time with the paused span excluded from its timer.
#[test]
fn stop_after_a_pause_closes_the_lap_at_the_stop_time() {
    let mut recording = Recording::start(at(0));
    recording.record(
        at(1),
        Sample {
            power: 200,
            ..Sample::default()
        },
    );
    recording.pause(at(10));
    recording.stop(at(20));

    let activity = recording.finish();
    assert_eq!(activity.events().len(), 2); // start, then the deduplicated stop
    assert_eq!(activity.laps().len(), 1);
    assert_eq!(activity.laps()[0].end, at(20));
    assert_eq!(activity.laps()[0].timer, 10);
    assert!(activity.invariants_hold());
}

/// A ride with no strap and no cadence sensor has no average or maximum for
/// either, and the FIT session writes the invalid sentinel, not zero.
#[test]
fn absent_sensor_averages_stay_absent_in_the_summary_and_file() {
    let mut recording = Recording::start(at(0));
    recording.record(
        at(1),
        Sample {
            power: 200,
            ..Sample::default()
        },
    );
    recording.stop(at(2));

    let activity = recording.finish();
    let summary = activity.summary();
    assert_eq!(summary.avg_heart_rate, None);
    assert_eq!(summary.max_heart_rate, None);
    assert_eq!(summary.avg_cadence, None);
    assert_eq!(summary.max_cadence, None);
    assert_eq!(summary.avg_power, 200);

    let file = decode(&activity.encode()).expect("the file decodes");
    let session = file
        .records
        .iter()
        .find(|record| record.global == GLOBAL_SESSION)
        .expect("session");
    for field in [16u8, 17, 18, 19] {
        assert_eq!(
            session.raw(field),
            Some(&[0xFF][..]),
            "field {field} must use the invalid sentinel"
        );
    }
}

/// A strap and a cadence sensor that did report keep their real averages.
#[test]
fn reported_sensor_averages_are_written() {
    let mut recording = Recording::start(at(0));
    recording.record(
        at(1),
        Sample {
            power: 200,
            cadence: Some(90),
            heart_rate: Some(150),
            ..Sample::default()
        },
    );
    recording.record(
        at(2),
        Sample {
            power: 220,
            cadence: Some(94),
            heart_rate: Some(154),
            ..Sample::default()
        },
    );
    recording.stop(at(3));

    let summary = recording.finish().summary();
    assert_eq!(summary.avg_heart_rate, Some(152));
    assert_eq!(summary.max_heart_rate, Some(154));
    assert_eq!(summary.avg_cadence, Some(92));
    assert_eq!(summary.max_cadence, Some(94));
}

/// The paused span is subtracted only where it overlaps the lap.
#[test]
fn lap_timer_subtracts_only_the_overlapping_pause() {
    let events = [
        TimerEvent {
            at: at(10),
            kind: EventKind::Start,
        },
        TimerEvent {
            at: at(20),
            kind: EventKind::Stop,
        },
        TimerEvent {
            at: at(30),
            kind: EventKind::Start,
        },
    ];
    assert_eq!(lap_timer(at(0), at(40), &events), 30);
    assert_eq!(lap_timer(at(15), at(35), &events), 10);
    assert_eq!(lap_timer(at(30), at(40), &events), 10);
}
