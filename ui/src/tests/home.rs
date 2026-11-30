//! Home metric, stepper and lock tests, split out to stay under the file-size guardrail.

use super::event;
use crate::State;
use crate::protocol::{
    Command, ControlMode, ControlState, Metrics, RecordingState, SeriesPoint, ServiceEventBody,
    SessionCommand, SessionSnapshot, Target,
};

#[test]
fn a_metrics_event_fills_the_home_tiles() {
    let mut s = State::default();
    assert_eq!(
        crate::home::metrics::power_text(&s),
        "--",
        "detached has no demo number"
    );

    s.apply(event(
        1,
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(248),
            cadence_rpm: Some(91),
            speed_kph: Some(31.4),
            heart_rate_bpm: Some(142),
            distance_km: Some(7.51),
            slope_pct: Some(3.5),
            elapsed_s: 120.0,
            power_3s_watts: Some(246),
            power_lap_avg_watts: Some(240),
            power_avg_watts: Some(235),
            power_max_watts: Some(410),
            heart_rate_lap_avg_bpm: Some(140),
            heart_rate_avg_bpm: Some(138),
            heart_rate_max_bpm: Some(161),
            cadence_lap_avg_rpm: Some(89),
            cadence_avg_rpm: Some(88),
            cadence_max_rpm: Some(101),
            interval_s: 45.0,
            energy_kcal: Some(128.0),
            gear: Some(7),
            target_ftp_percent: Some(95.0),
            ..Metrics::default()
        }),
    ));

    assert_eq!(crate::home::metrics::power_text(&s), "248");
    assert_eq!(crate::home::metrics::power_3s_text(&s), "246");
    assert_eq!(crate::home::metrics::heart_rate_text(&s), "142");
    assert_eq!(crate::home::metrics::heart_rate_lap_text(&s), "140");
    assert_eq!(crate::home::metrics::heart_rate_avg_text(&s), "138");
    assert_eq!(crate::home::metrics::heart_rate_max_text(&s), "161");
    assert_eq!(crate::home::metrics::cadence_text(&s), "91");
    assert_eq!(crate::home::metrics::cadence_lap_text(&s), "89");
    assert_eq!(crate::home::metrics::cadence_avg_text(&s), "88");
    assert_eq!(crate::home::metrics::cadence_max_text(&s), "101");
    assert_eq!(crate::home::metrics::speed_text(&s), "31.4");
    assert_eq!(crate::home::metrics::distance_text(&s), "7.51");
    assert_eq!(crate::home::metrics::slope_text(&s), "3.5");
    assert_eq!(crate::home::metrics::interval_text(&s), "00:45");
    assert_eq!(crate::home::metrics::energy_text(&s), "128");
    assert_eq!(crate::home::metrics::gear_text(&s), "7");
    assert_eq!(crate::home::metrics::target_ftp_text(&s), "95%");
    assert_eq!(
        s.session.elapsed_s, 120.0,
        "the sample carries the service's clock"
    );
}

#[test]
fn the_interval_tile_falls_back_to_the_timeline_before_the_first_sample() {
    let mut s = State::default();
    s.session.timeline = Some(crate::protocol::WorkoutTimeline {
        interval_elapsed_s: 7.0,
        ..crate::protocol::WorkoutTimeline::default()
    });
    assert_eq!(crate::home::metrics::interval_text(&s), "00:07");
}

#[test]
fn a_snapshot_seeds_the_live_graph_history() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Snapshot(SessionSnapshot {
            series: vec![
                SeriesPoint {
                    elapsed_s: 1.0,
                    power_watts: Some(180),
                    ..SeriesPoint::default()
                },
                SeriesPoint {
                    elapsed_s: 2.0,
                    power_watts: Some(190),
                    ..SeriesPoint::default()
                },
            ],
            ..SessionSnapshot::default()
        }),
    ));

    assert_eq!(s.series.len(), 2);
    assert_eq!(s.series[0].power_watts, Some(180));
}

#[test]
fn metrics_samples_extend_the_graph_at_one_point_per_second() {
    let mut s = State::default();
    s.session.recording = RecordingState::Started;
    s.apply(event(
        1,
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(180),
            elapsed_s: 1.0,
            ..Metrics::default()
        }),
    ));
    // A second sample in the same second updates the point instead of drawing a spike.
    s.apply(event(
        2,
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(240),
            elapsed_s: 1.0,
            ..Metrics::default()
        }),
    ));
    assert_eq!(s.series.len(), 1);
    assert_eq!(s.series[0].power_watts, Some(240));

    s.apply(event(
        3,
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(200),
            elapsed_s: 2.0,
            ..Metrics::default()
        }),
    ));
    assert_eq!(s.series.len(), 2);
    assert_eq!(s.series[1].elapsed_s, 2.0);
}

#[test]
fn a_stopped_view_does_not_grow_the_graph() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Metrics(Metrics {
            power_watts: Some(180),
            elapsed_s: 0.0,
            ..Metrics::default()
        }),
    ));
    assert!(
        s.series.is_empty(),
        "the graph is a ride history, not an idle feed"
    );
}

#[test]
fn a_new_ride_clears_the_previous_graph() {
    let mut s = State::default();
    s.session.recording = RecordingState::Started;
    s.series = vec![SeriesPoint {
        elapsed_s: 1.0,
        power_watts: Some(180),
        ..SeriesPoint::default()
    }];

    s.apply(event(
        1,
        ServiceEventBody::Recording(RecordingState::Stopped),
    ));
    s.apply(event(
        2,
        ServiceEventBody::Recording(RecordingState::Started),
    ));

    assert!(
        s.series.is_empty(),
        "a fresh ride starts with an empty graph"
    );
}

#[test]
fn absent_metrics_render_dashes_in_every_home_slot() {
    let s = State::default();

    assert_eq!(crate::home::metrics::power_text(&s), "--");
    assert_eq!(crate::home::metrics::power_3s_text(&s), "--");
    assert_eq!(crate::home::metrics::heart_rate_lap_text(&s), "--");
    assert_eq!(crate::home::metrics::heart_rate_avg_text(&s), "--");
    assert_eq!(crate::home::metrics::heart_rate_max_text(&s), "--");
    assert_eq!(crate::home::metrics::cadence_lap_text(&s), "--");
    assert_eq!(crate::home::metrics::cadence_avg_text(&s), "--");
    assert_eq!(crate::home::metrics::cadence_max_text(&s), "--");
    assert_eq!(crate::home::metrics::interval_text(&s), "--");
    assert_eq!(crate::home::metrics::energy_text(&s), "--");
    assert_eq!(crate::home::metrics::gear_text(&s), "--");
    assert_eq!(crate::home::metrics::target_text(&s), "--");
    assert_eq!(crate::home::metrics::target_ftp_text(&s), "--");
    assert_eq!(
        crate::home::metrics::small_stat(&s),
        ("POWER LAP", "--".to_owned())
    );
}

#[test]
fn the_small_stat_pager_shows_real_values() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Metrics(Metrics {
            power_lap_avg_watts: Some(190),
            power_avg_watts: Some(181),
            energy_kcal: Some(425.0),
            gear: Some(4),
            ..Metrics::default()
        }),
    ));

    assert_eq!(
        crate::home::metrics::small_stat(&s),
        ("POWER LAP", "190".to_owned())
    );
    crate::home::metrics::advance_small_stat(&mut s, 1);
    assert_eq!(
        crate::home::metrics::small_stat(&s),
        ("POWER AVG", "181".to_owned())
    );
    crate::home::metrics::advance_small_stat(&mut s, 2);
    assert_eq!(
        crate::home::metrics::small_stat(&s),
        ("KCAL", "425".to_owned())
    );
    crate::home::metrics::advance_small_stat(&mut s, 3);
    assert_eq!(
        crate::home::metrics::small_stat(&s),
        ("GEAR", "4".to_owned())
    );
}

#[test]
fn the_stepper_changes_the_active_targets_own_unit() {
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::Erg { watts: 250 }), true),
        Some(Target::Erg { watts: 255 })
    );
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::Erg { watts: 250 }), false),
        Some(Target::Erg { watts: 245 })
    );
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::Resistance { level: 30 }), true),
        Some(Target::Resistance { level: 31 })
    );
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::Resistance { level: 30 }), false),
        Some(Target::Resistance { level: 29 })
    );
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::Sim { grade_pct: 4.0 }), true),
        Some(Target::Sim { grade_pct: 4.5 })
    );
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::Sim { grade_pct: 4.0 }), false),
        Some(Target::Sim { grade_pct: 3.5 })
    );
    assert_eq!(
        crate::home::controls::stepped_target(Some(Target::VirtualGear { gear: 7 }), true),
        None,
        "virtual gear is not a stepper target"
    );
    assert_eq!(
        crate::home::controls::stepped_target(None, true),
        Some(Target::Erg { watts: 180 }),
        "the first press starts ERG at the design default"
    );
}

#[test]
fn a_stepper_press_keeps_the_active_mode() {
    let mut s = State::default();
    s.session.control.target = Some(Target::Sim { grade_pct: 2.0 });
    crate::home::controls::request_step(&mut s, true);

    assert_eq!(
        s.outbox,
        vec![Command::SendCommand(SessionCommand::SetTarget(
            Target::Sim { grade_pct: 2.5 }
        ))]
    );
}

#[test]
fn mode_cells_restore_the_last_target_for_that_mode() {
    let mut s = State::default();
    s.remember_target(Target::Erg { watts: 250 });
    s.remember_target(Target::Resistance { level: 30 });
    s.remember_target(Target::Sim { grade_pct: 4.0 });

    assert_eq!(
        crate::home::controls::mode_target(s.target_memory, ControlMode::Erg),
        Some(Target::Erg { watts: 250 })
    );
    assert_eq!(
        crate::home::controls::mode_target(s.target_memory, ControlMode::Resistance),
        Some(Target::Resistance { level: 30 })
    );
    assert_eq!(
        crate::home::controls::mode_target(s.target_memory, ControlMode::Sim),
        Some(Target::Sim { grade_pct: 4.0 })
    );
}

#[test]
fn the_lock_blocks_mode_changes_but_not_target_changes() {
    let mut s = State::default();
    s.session.control.target = Some(Target::Erg { watts: 200 });
    s.session.control.locked = true;

    crate::home::controls::request_mode(&mut s, ControlMode::Resistance);
    assert!(s.outbox.is_empty(), "a locked mode change sends nothing");

    crate::home::controls::request_step(&mut s, true);
    assert_eq!(
        s.outbox,
        vec![Command::SendCommand(SessionCommand::SetTarget(
            Target::Erg { watts: 205 }
        ))],
        "the amount inside the active mode still changes"
    );
}

#[test]
fn the_lock_toggle_sends_the_desired_state() {
    let mut s = State::default();
    crate::home::controls::toggle_lock(&mut s);
    assert_eq!(
        s.outbox,
        vec![Command::SendCommand(SessionCommand::SetControlLock {
            locked: true
        })]
    );

    s.outbox.clear();
    s.session.control.locked = true;
    crate::home::controls::toggle_lock(&mut s);
    assert_eq!(
        s.outbox,
        vec![Command::SendCommand(SessionCommand::SetControlLock {
            locked: false
        })]
    );
}

#[test]
fn a_locked_service_event_updates_the_view_and_memory() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Control(ControlState {
            target: Some(Target::Resistance { level: 42 }),
            locked: true,
        }),
    ));

    assert!(s.session.control.locked);
    assert_eq!(s.target_memory.resistance_level, 42);
}

#[test]
fn an_attached_service_without_metrics_shows_placeholders() {
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Snapshot(SessionSnapshot::default()),
    ));

    assert!(s.attached());
    assert_eq!(crate::home::metrics::power_text(&s), "--");
    assert_eq!(crate::home::metrics::heart_rate_text(&s), "--");
    assert_eq!(crate::home::metrics::speed_text(&s), "--");
}
