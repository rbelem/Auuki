//! The recording observer the host installs for a wake lock.
//!
//! The observer is told the current state when it is installed, so a session restored after
//! a process death starts awake, and it is told every open and close afterwards.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use auuki_protocol::{Command, RecordingState, ServiceEventBody, SessionCommand, UiEvent};
use auuki_service::service::{run_core, CoreMsg};

/// Read events until one matches.
fn until(events: &mpsc::Receiver<UiEvent>, done: impl Fn(&ServiceEventBody) -> bool) {
    loop {
        let UiEvent::ServiceEvent(event) =
            events.recv_timeout(Duration::from_secs(2)).expect("event")
        else {
            panic!("service detached");
        };
        if done(&event.body) {
            return;
        }
    }
}

fn recording(body: &ServiceEventBody, expected: RecordingState) -> bool {
    matches!(body, ServiceEventBody::Recording(state) if *state == expected)
}

#[test]
fn the_observer_is_told_the_current_state_and_every_change() {
    let (inbox, core) = mpsc::sync_channel(16);
    thread::spawn(move || run_core(core, None));

    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    inbox
        .send(CoreMsg::ObserveRecording(Arc::new(move |active| {
            sink.lock().expect("observer log").push(active);
        })))
        .expect("observer");

    let (tx, events) = mpsc::channel();
    inbox
        .send(CoreMsg::Connected {
            id: 1,
            tx,
            attached: Arc::new(AtomicBool::new(false)),
        })
        .expect("connect");
    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::Attach,
        })
        .expect("attach");
    until(&events, |body| {
        matches!(body, ServiceEventBody::Snapshot(_))
    });

    assert_eq!(
        seen.lock().expect("observer log").as_slice(),
        &[false],
        "installing the observer reports the idle state immediately"
    );

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::SendCommand(SessionCommand::StartRecording),
        })
        .expect("start");
    until(&events, |body| recording(body, RecordingState::Started));
    assert_eq!(
        seen.lock().expect("observer log").last(),
        Some(&true),
        "an open ride must keep the screen awake"
    );

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::SendCommand(SessionCommand::PauseRecording),
        })
        .expect("pause");
    until(&events, |body| recording(body, RecordingState::Paused));
    assert_eq!(
        seen.lock().expect("observer log").last(),
        Some(&true),
        "a pause is still a ride in progress"
    );

    inbox
        .send(CoreMsg::Client {
            id: 1,
            command: Command::SendCommand(SessionCommand::StopRecording),
        })
        .expect("stop");
    until(&events, |body| recording(body, RecordingState::Stopped));
    assert_eq!(
        seen.lock().expect("observer log").last(),
        Some(&false),
        "stopping the ride releases the screen"
    );
}
