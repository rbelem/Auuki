//! Wire-shape tests for the additive sync types.

use auuki_protocol::{
    DownloadedActivity, ServiceSync, SyncAuthState, SyncService, SyncSnapshot, SyncUploadState,
};

#[test]
fn a_snapshot_round_trips_with_pinned_names() {
    let snapshot = SyncSnapshot {
        strava: ServiceSync {
            auth: SyncAuthState::Connected,
            upload: SyncUploadState::Success,
            account: Some("rider".to_owned()),
            remote_id: Some("987654321".to_owned()),
        },
        intervals_icu: ServiceSync {
            auth: SyncAuthState::Failed,
            upload: SyncUploadState::None,
            account: None,
            remote_id: None,
        },
    };

    let json = serde_json::to_value(&snapshot).expect("serialize");
    assert_eq!(json["intervals_icu"]["auth"], "failed");
    assert_eq!(json["strava"]["upload"], "success");
    assert_eq!(json["strava"]["remote_id"], "987654321");
    let back: SyncSnapshot = serde_json::from_value(json).expect("deserialize");
    assert_eq!(back, snapshot);
}

#[test]
fn a_downloaded_activity_keeps_absent_metrics_absent() {
    let activity = DownloadedActivity {
        service: SyncService::IntervalsIcu,
        id: "i123456".to_owned(),
        name: Some("Threshold 2x20".to_owned()),
        started_at: Some("2026-11-29T07:15:00".to_owned()),
        distance_m: Some(41234.5),
        moving_time_s: Some(3600),
        average_heart_rate_bpm: Some(152),
        max_heart_rate_bpm: None,
    };

    let json = serde_json::to_value(&activity).expect("serialize");
    assert_eq!(json["service"], "intervals_icu");
    assert_eq!(json["max_heart_rate_bpm"], serde_json::Value::Null);
    let back: DownloadedActivity = serde_json::from_value(json).expect("deserialize");
    assert_eq!(back, activity);
}

#[test]
fn sync_states_default_to_disconnected_and_no_upload() {
    let snapshot = SyncSnapshot::default();
    assert_eq!(snapshot.strava.auth, SyncAuthState::Disconnected);
    assert_eq!(snapshot.strava.upload, SyncUploadState::None);
    assert_eq!(snapshot.intervals_icu.auth, SyncAuthState::Disconnected);
    assert!(!snapshot.strava.upload.is_loading());
}
