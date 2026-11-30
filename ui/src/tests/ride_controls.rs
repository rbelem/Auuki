//! The ride stop control and finished-activity hand-off, split out to keep the test
//! module under the 600-line guardrail.

use super::*;

// --- ride stop control -----------------------------------------------------------------

#[test]
fn stop_while_riding_asks_then_confirms_and_queues_the_stop_command() {
    let mut s = State::default();
    s.session.recording = RecordingState::Started;

    s.ride_stop(widgets::StopAction::Ask);
    assert_eq!(s.stop_prompt, widgets::StopPrompt::Confirm);
    assert!(s.outbox.is_empty(), "asking for confirmation sends nothing");

    s.ride_stop(widgets::StopAction::Cancel);
    assert_eq!(s.stop_prompt, widgets::StopPrompt::Idle);
    assert!(s.outbox.is_empty(), "cancelling sends nothing");

    s.ride_stop(widgets::StopAction::Ask);
    s.ride_stop(widgets::StopAction::Confirm);
    assert_eq!(s.stop_prompt, widgets::StopPrompt::Idle);
    assert_eq!(
        s.outbox,
        vec![Command::SendCommand(SessionCommand::StopRecording)]
    );
}

#[test]
fn a_stopped_recording_offers_no_stop_control_and_queues_nothing() {
    let mut s = State::default();
    assert_eq!(s.session.recording, RecordingState::Stopped);

    s.ride_stop(widgets::StopAction::Ask);
    assert_eq!(s.stop_prompt, widgets::StopPrompt::Idle);
    assert!(s.outbox.is_empty());
}

#[test]
fn the_service_stopped_event_closes_an_open_confirmation() {
    let mut s = State::default();
    s.session.recording = RecordingState::Started;
    s.ride_stop(widgets::StopAction::Ask);
    assert_eq!(s.stop_prompt, widgets::StopPrompt::Confirm);

    s.apply(event(
        1,
        ServiceEventBody::Recording(RecordingState::Stopped),
    ));

    assert_eq!(s.session.recording, RecordingState::Stopped);
    assert_eq!(s.stop_prompt, widgets::StopPrompt::Idle);
    assert!(
        s.outbox.is_empty(),
        "the view never sends on the service's behalf"
    );
}

#[test]
fn a_stopped_snapshot_zeroes_the_clock_and_exposes_the_finished_activity() {
    let activity = std::path::PathBuf::from("/data/user/0/dev.rune.hello/files/auuki-activity.fit");
    let mut s = State::default();
    s.apply(event(
        1,
        ServiceEventBody::Snapshot(SessionSnapshot {
            recording: RecordingState::Stopped,
            elapsed_s: 0.0,
            activity: Some(activity.clone()),
            ..SessionSnapshot::default()
        }),
    ));

    assert_eq!(clock(s.session.elapsed_s), "00:00");
    assert_eq!(s.session.activity, Some(activity));
    assert_eq!(
        widgets::save_status_text(&s),
        "AUUKI",
        "the private path is never rendered in its place"
    );
}

#[test]
fn the_bottom_bar_reports_the_last_save_result() {
    let mut s = State::default();
    assert_eq!(widgets::save_status_text(&s), "AUUKI");

    s.session.workouts.selected = Some("dijon".to_owned());
    s.session.workouts.workouts = vec![crate::protocol::WorkoutSummary {
        id: "dijon".to_owned(),
        name: "Dijon".to_owned(),
        selected: true,
        ..crate::protocol::WorkoutSummary::default()
    }];
    assert_eq!(
        widgets::save_status_text(&s),
        "Dijon",
        "the idle label names the selected workout"
    );

    s.save_status = export::SaveStatus::Saved;
    assert_eq!(widgets::save_status_text(&s), "SAVED");

    s.save_status = export::SaveStatus::Failed;
    assert_eq!(widgets::save_status_text(&s), "SAVE FAILED");
}

#[test]
fn confirming_stop_sends_stop_recording_over_the_wire() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let fake_service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        authenticate(&mut stream);
        assert_eq!(read_frame::<Command>(&mut stream), Command::Attach);
        write_frame(&mut stream, &snapshot(1, RecordingState::Started, 10.0));
        let command = read_frame::<Command>(&mut stream);
        thread::sleep(Duration::from_millis(150));
        command
    });

    let mut s = State {
        token_override: Some(TOKEN.to_owned()),
        ..State::default()
    };
    s.attach_to(addr);
    wait_for(&mut s, |s| s.attached());

    s.ride_stop(widgets::StopAction::Ask);
    s.ride_stop(widgets::StopAction::Confirm);
    wait_for(&mut s, |s| s.outbox.is_empty());

    assert_eq!(
        fake_service.join().expect("fake service"),
        Command::SendCommand(SessionCommand::StopRecording)
    );
}
