//! The live power path: FTMS bytes -> decoder -> `Event::PowerSample` -> reducer.
//!
//! The transport thread only sends `CoreMsg::PowerSample`; these tests pin the two
//! halves either side of that seam, so a regression in either one fails here.

use std::time::{Duration, Instant};

use auuki_ble::ftms::indoor_bike_data::decode;
use auuki_ble::{PowerSample, PowerSampler};
use auuki_service::{transition, Event, Session, WatchStatus};

/// flags 0x0041: speed absent (bit 0 set), instantaneous power present.
fn ftms_power_frame(watts: u16) -> [u8; 4] {
    let [low, high] = watts.to_le_bytes();
    [0x41, 0x00, low, high]
}

fn apply_frame(session: Session, frame: &[u8]) -> Session {
    let data = decode(frame).expect("the frame decodes");
    let watts = data.power_w.expect("power is present");
    transition(session, Event::PowerSample(i32::from(watts))).0
}

#[test]
fn four_seconds_of_zero_power_auto_pause_the_recording() {
    // Recording with a started workout, as after the rider pressed start.
    let riding = transition(Session::new(), Event::UiWorkoutStart).0;
    assert_eq!(riding.watch_status, WatchStatus::Started);

    let mut session = riding;
    for second in 1..=4 {
        session = apply_frame(session, &ftms_power_frame(0));
        if second < 4 {
            assert_eq!(session.watch_status, WatchStatus::Started);
            assert!(!session.has_been_auto_paused);
        }
    }

    assert_eq!(session.watch_status, WatchStatus::Paused);
    assert!(session.has_been_auto_paused);
    assert!(auuki_service::invariants_hold(&session));
}

#[test]
fn power_above_the_resume_threshold_restarts_the_recording() {
    let riding = transition(Session::new(), Event::UiWorkoutStart).0;
    let mut session = riding;
    for _ in 0..4 {
        session = apply_frame(session, &ftms_power_frame(0));
    }
    assert!(session.has_been_auto_paused);

    session = apply_frame(session, &ftms_power_frame(200));
    assert_eq!(session.watch_status, WatchStatus::Started);
    assert!(!session.has_been_auto_paused);
}

#[test]
fn a_four_hertz_notification_burst_is_one_second_of_power() {
    let start = Instant::now();
    let mut sampler = PowerSampler::default();
    let mut emitted = 0;
    for notification in 0..4 {
        let data = decode(&ftms_power_frame(0)).expect("the frame decodes");
        sampler.observe(data.power_sample().expect("power is present"));
        let now = start + Duration::from_millis(notification * 250);
        if sampler.emit(now).is_some() {
            emitted += 1;
        }
    }

    assert_eq!(
        emitted, 1,
        "the reducer must see one sample per second, not per notification"
    );
    let sample: PowerSample = decode(&ftms_power_frame(180))
        .expect("the frame decodes")
        .power_sample()
        .expect("power is present");
    assert_eq!(sample.watts, 180);
}
