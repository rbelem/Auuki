use super::*;
use crate::protocol::{
    DeviceSlot, DeviceState, ServiceEvent, ServiceEventBody, SessionSnapshot, Settings,
};

fn attached_state(metrics: Option<Metrics>) -> State {
    let mut s = State::default();
    s.apply(ServiceEvent {
        seq: auuki_protocol::Seq(1),
        body: ServiceEventBody::Snapshot(SessionSnapshot {
            device: DeviceState::default(),
            metrics,
            ..SessionSnapshot::default()
        }),
    });
    s
}

#[test]
fn a_detached_home_has_no_sample_values() {
    let s = State::default();
    for value in [
        power_text(&s),
        heart_rate_text(&s),
        cadence_text(&s),
        speed_text(&s),
        distance_text(&s),
        slope_text(&s),
    ] {
        assert_eq!(value, "--");
    }
}

#[test]
fn imperial_units_change_speed_distance_and_weight_text() {
    let mut s = attached_state(Some(Metrics {
        speed_kph: Some(32.18688),
        distance_km: Some(16.09344),
        ..Metrics::default()
    }));
    assert_eq!(speed_text(&s), "32.2");
    assert_eq!(distance_text(&s), "16.09");
    s.session.settings.units = crate::protocol::Units::Imperial;
    assert_eq!(speed_text(&s), "20.0");
    assert_eq!(distance_text(&s), "10.00");
}

#[test]
fn ftp_drives_the_relative_target_and_the_power_zone() {
    let mut s = State::default();
    s.session.settings = Settings {
        ftp_watts: 200,
        ..Settings::default()
    };
    s.session.control.target = Some(Target::Erg { watts: 150 });
    assert_eq!(target_ftp_text(&s), "75%");
    assert_eq!(power_zone(Some(100), 200), PowerZone::Recovery);
    assert_eq!(power_zone(Some(160), 200), PowerZone::Tempo);
    assert_eq!(power_zone(Some(220), 200), PowerZone::Vo2Max);
    assert_eq!(power_zone(None, 200), PowerZone::None);
}

#[test]
fn connected_connecting_and_detached_trainer_words_differ() {
    let mut s = State::default();
    assert_eq!(trainer_word(&s), "DISCONNECTED");
    s.session.device.status = DeviceStatus::Connecting;
    assert_eq!(trainer_word(&s), "CONNECTING");
    s.session.device.status = DeviceStatus::Connected;
    s.session.device.name = Some("KICKR".to_owned());
    assert_eq!(trainer_word(&s), "KICKR");
}

#[test]
fn the_hrm_status_word_follows_the_live_link() {
    let mut s = State::default();
    assert_eq!(hrm_status_text(&s), "--");
    s.session.device.devices = vec![DeviceSlot {
        id: "AA:02".to_owned(),
        role: DeviceRole::HeartRate,
        status: DeviceStatus::Connecting,
        name: None,
    }];
    assert_eq!(hrm_status_text(&s), "CONNECTING");
    s.session.device.devices[0].status = DeviceStatus::Connected;
    assert_eq!(hrm_status_text(&s), "CONNECTED");
}

#[test]
fn a_status_strip_names_each_connection_state() {
    let detached = State::default();
    assert!(status_state(&detached).0.contains("NO SERVICE"));

    let mut attached = attached_state(None);
    assert!(status_state(&attached).0.contains("LIVE"));

    attached.needs_resync = true;
    assert!(status_state(&attached).0.contains("RESYNCING"));

    attached.needs_resync = false;
    attached.last_error = Some(RpcError::Disconnected);
    assert!(status_state(&attached).0.contains("DISCONNECTED"));
}

#[test]
fn tile_and_small_stat_selections_move_through_the_document() {
    let mut s = State::default();
    advance_tile_stack(&mut s, Stack::Power, 2);
    assert_eq!(s.session.settings.tiles.power, 1);
    assert_eq!(small_stat_label(&s), "POWER LAP");
    advance_small_stat(&mut s);
    assert_eq!(s.session.settings.tiles.small_stat, 1);
    assert_eq!(small_stat_label(&s), "POWER AVG");
}
