//! Intervals.icu provider against recorded fixtures. No socket, no credential.
//!
//! The upload-race test crosses both layers: the reducer emits a path, the file is edited
//! after that transition, and the provider sends the new bytes. A cached byte buffer would
//! fail this test.

mod common;

use std::path::Path;

use auuki_protocol::PlannedWorkouts;
use auuki_service::sync::http::{base64_encode, HttpResponse, Method};
use auuki_service::sync::intervals::{select_today, ActivityQuery, IntervalsClient, PlannedQuery};
use auuki_service::sync::{
    transition, Effect, Event, RateLimit, Service, SyncError, SyncState, UploadState,
};
use common::{contains, ScratchFile, ScriptedTransport};

const ACTIVITIES: &str = include_str!("fixtures/sync/intervals_activities.json");
const CREATED: &[u8] = include_bytes!("fixtures/sync/intervals_activity.json");
const STREAMS: &str = include_str!("fixtures/sync/intervals_streams.json");
const EVENTS: &str = include_str!("fixtures/sync/intervals_events.json");

fn connected(service: Service) -> SyncState {
    let (state, _) = transition(SyncState::new(), Event::ConnectRequested(service));
    transition(
        state,
        Event::ConnectSucceeded {
            service,
            account: "rider".to_owned(),
        },
    )
    .0
}

#[test]
fn list_activities_sends_api_key_auth_and_parses_the_fixture() {
    let transport =
        ScriptedTransport::new(vec![HttpResponse::new(200, ACTIVITIES.as_bytes().to_vec())]);
    let seen = transport.clone();
    let client = IntervalsClient::new(transport, "i42", "sekret");
    let query = ActivityQuery {
        oldest: Some("2026-11-01".to_owned()),
        newest: None,
    };

    let activities = client.list_activities(&query).expect("activities");

    assert_eq!(activities.len(), 2);
    assert_eq!(activities[0].id, "i123456");
    assert_eq!(activities[0].name.as_deref(), Some("Threshold 2x20"));
    let ride = activities[0].downloaded();
    assert_eq!(ride.id, "i123456");
    assert_eq!(ride.distance_m, Some(41234.5));
    assert_eq!(ride.moving_time_s, Some(3600));
    assert_eq!(ride.average_heart_rate_bpm, Some(152));
    assert_eq!(ride.max_heart_rate_bpm, Some(181));

    let request = seen.last_request();
    assert_eq!(request.method, Method::Get);
    assert_eq!(
        request.url,
        "https://intervals.icu/api/v1/athlete/i42/activities?oldest=2026-11-01"
    );
    let expected = format!("Basic {}", base64_encode(b"API_KEY:sekret"));
    assert_eq!(
        request.header_value("authorization"),
        Some(expected.as_str())
    );
}

#[test]
fn planned_workouts_parse_the_calendar_and_select_one_today_event() {
    let transport =
        ScriptedTransport::new(vec![HttpResponse::new(200, EVENTS.as_bytes().to_vec())]);
    let seen = transport.clone();
    let client = IntervalsClient::new(transport, "i42", "sekret");
    let query = PlannedQuery {
        oldest: Some("2026-11-29".to_owned()),
        newest: Some("2026-12-01".to_owned()),
    };

    let events = client.planned_workouts(&query).expect("calendar");
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].id, "i9001");
    assert_eq!(
        events[0].start_date_local.as_deref(),
        Some("2026-11-30T00:00:00")
    );

    let mut planned = PlannedWorkouts {
        workouts: events.iter().map(|event| event.planned()).collect(),
        ..PlannedWorkouts::default()
    };
    assert_eq!(planned.workouts[0].date, "2026-11-30");
    assert_eq!(planned.workouts[0].name, "Sweet Spot 3x12");
    assert_eq!(planned.workouts[0].category, "WORKOUT");
    assert_eq!(planned.workouts[0].duration_s, 3600.0);
    assert_eq!(planned.workouts[0].plan.intervals.len(), 3);
    assert_eq!(
        planned.workouts[0].plan.intervals[1].target.ftp_percent,
        Some(88.0)
    );
    assert_eq!(
        planned.workouts[0].plan.intervals[1].messages[0].message,
        "Sweet spot"
    );

    let selected = select_today(&mut planned, "2026-11-30");
    assert_eq!(selected.as_deref(), Some("i9001"));
    assert_eq!(
        planned
            .workouts
            .iter()
            .filter(|workout| workout.selected)
            .count(),
        1,
        "two events today must still yield one selected row"
    );
    assert!(planned.workouts[0].selected);
    assert!(!planned.workouts[1].selected);
    assert!(!planned.workouts[2].selected);

    let request = seen.last_request();
    assert_eq!(request.method, Method::Get);
    assert_eq!(
        request.url,
        "https://intervals.icu/api/v1/athlete/i42/events?oldest=2026-11-29&newest=2026-12-01"
    );
    let expected = format!("Basic {}", base64_encode(b"API_KEY:sekret"));
    assert_eq!(
        request.header_value("authorization"),
        Some(expected.as_str())
    );
}

#[test]
fn list_activities_maps_unauthorized_without_leaking_a_body() {
    let transport = ScriptedTransport::new(vec![HttpResponse::new(401, b"{}".to_vec())]);
    let client = IntervalsClient::new(transport, "i42", "sekret");

    assert_eq!(
        client.list_activities(&ActivityQuery::default()),
        Err(SyncError::Unauthorized)
    );
}

#[test]
fn a_429_keeps_both_rate_limit_headers() {
    let response = HttpResponse::new(429, b"{}".to_vec())
        .header("Retry-After", "17")
        .header("X-RateLimit-Reset", "1764500000");
    let transport = ScriptedTransport::new(vec![response]);
    let client = IntervalsClient::new(transport, "i42", "sekret");

    assert_eq!(
        client.list_activities(&ActivityQuery::default()),
        Err(SyncError::RateLimited(RateLimit {
            retry_after_s: Some(17),
            reset_epoch_s: Some(1_764_500_000),
        }))
    );
}

#[test]
fn upload_reads_the_fit_after_the_request_transition() {
    let scratch = ScratchFile::new("race");
    scratch.write(b"FIT-ONE");

    let (state, effects) = transition(
        connected(Service::IntervalsIcu),
        Event::UploadRequested {
            service: Service::IntervalsIcu,
            fit_path: scratch.path.clone(),
        },
    );
    assert_eq!(
        state.slot(Service::IntervalsIcu).upload,
        UploadState::Loading
    );
    let Effect::UploadFit { fit_path, .. } = &effects[0] else {
        panic!("the reducer must emit UploadFit, got {:?}", effects);
    };

    // The file changes after the transition. The provider must send the new bytes.
    scratch.write(b"FIT-TWO");
    let transport = ScriptedTransport::new(vec![HttpResponse::new(200, CREATED.to_vec())]);
    let seen = transport.clone();
    let client = IntervalsClient::new(transport, "i42", "sekret");

    let uploaded = client.upload_fit(fit_path).expect("upload");

    assert_eq!(uploaded.id, "i123458");
    let request = seen.last_request();
    assert_eq!(request.method, Method::Post);
    assert_eq!(
        request.url,
        "https://intervals.icu/api/v1/athlete/i42/activities"
    );
    assert!(request
        .header_value("content-type")
        .is_some_and(|value| value.starts_with("multipart/form-data; boundary=")));
    assert!(contains(&request.body, b"FIT-TWO"));
    assert!(!contains(&request.body, b"FIT-ONE"));
    assert!(contains(&request.body, b"name=\"file\""));
    assert!(contains(&request.body, b"filename=\"activity.fit\""));
}

#[test]
fn upload_maps_a_4xx_to_a_typed_http_error() {
    let scratch = ScratchFile::new("reject");
    scratch.write(b"not-a-fit");
    let transport = ScriptedTransport::new(vec![HttpResponse::new(
        422,
        br#"{"error":"unreadable file"}"#.to_vec(),
    )]);
    let client = IntervalsClient::new(transport, "i42", "sekret");

    match client.upload_fit(&scratch.path) {
        Err(SyncError::Http { status, .. }) => assert_eq!(status, 422),
        other => panic!("expected a typed http error, got {other:?}"),
    }
}

#[test]
fn a_missing_fit_is_typed_and_never_touches_the_transport() {
    let scratch = ScratchFile::new("missing");
    let missing = scratch.path.with_file_name("absent.fit");
    let transport = ScriptedTransport::new(vec![]);
    let seen = transport.clone();
    let client = IntervalsClient::new(transport, "i42", "sekret");

    match client.upload_fit(Path::new(&missing)) {
        Err(SyncError::FitRead { .. }) => {}
        other => panic!("expected FitRead, got {other:?}"),
    }
    assert!(seen.requests().is_empty());
}

#[test]
fn activity_streams_keep_known_and_unknown_series() {
    let transport =
        ScriptedTransport::new(vec![HttpResponse::new(200, STREAMS.as_bytes().to_vec())]);
    let client = IntervalsClient::new(transport, "i42", "sekret");

    let streams = client.activity_streams("i123456").expect("streams");

    assert_eq!(streams.time, vec![0.0, 1.0, 2.0, 3.0]);
    assert_eq!(streams.watts.last(), Some(&260.0));
    assert_eq!(streams.heartrate.last(), Some(&140.0));
    assert!(streams.other.contains_key("unknown_stream"));
}

#[test]
fn debug_redacts_the_api_key_and_the_authorization_header() {
    let transport =
        ScriptedTransport::new(vec![HttpResponse::new(200, ACTIVITIES.as_bytes().to_vec())]);
    let seen = transport.clone();
    let client = IntervalsClient::new(transport, "i42", "sekret");

    assert!(!format!("{client:?}").contains("sekret"));
    client
        .list_activities(&ActivityQuery::default())
        .expect("activities");
    let debug = format!("{:?}", seen.last_request());
    assert!(!debug.contains("sekret"));
    assert!(!debug.contains(&base64_encode(b"API_KEY:sekret")));
    assert!(debug.contains("<redacted>"));
}

#[test]
fn base64_matches_rfc_4648_vectors() {
    for (plain, encoded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64_encode(plain.as_bytes()), encoded);
    }
}
