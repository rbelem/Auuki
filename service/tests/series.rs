//! The live graph series: one point per started second, a bounded snapshot, and a reattach
//! that can draw immediately.
//!
//! Drives the real core over its message channel, so the series is the one a phone runs.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use auuki_protocol::{
    Command, RecordingState, Seq, ServiceEvent, ServiceEventBody, SessionCommand, UiEvent,
    LIVE_SERIES_LEN,
};
use auuki_service::metrics::SensorReading;
use auuki_service::service::{run_core, CoreMsg};

struct Harness {
    inbox: mpsc::SyncSender<CoreMsg>,
    events: mpsc::Receiver<UiEvent>,
    last: Seq,
}

impl Harness {
    fn attach() -> Self {
        let (inbox, core) = mpsc::sync_channel(16);
        thread::spawn(move || run_core(core, None));

        let (tx, events) = mpsc::channel();
        let attached = Arc::new(AtomicBool::new(false));
        inbox
            .send(CoreMsg::Connected {
                id: 1,
                tx,
                attached,
            })
            .expect("connect");
        inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::Attach,
            })
            .expect("attach");

        let mut harness = Self {
            inbox,
            events,
            last: Seq(0),
        };
        assert!(matches!(harness.next().body, ServiceEventBody::Snapshot(_)));
        harness
    }

    fn send(&self, command: SessionCommand) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::SendCommand(command),
            })
            .expect("send command");
    }

    fn power(&self, watts: i32) {
        self.inbox
            .send(CoreMsg::SensorSample(SensorReading::Power {
                watts,
                cadence_rpm: None,
                speed_kph: None,
            }))
            .expect("sensor sample");
    }

    fn tick(&self, tick: u64) {
        self.inbox.send(CoreMsg::Tick { tick }).expect("tick");
    }

    /// Ask again, as a client does after a disconnect: the answer carries the history.
    fn reattach(&self) {
        self.inbox
            .send(CoreMsg::Client {
                id: 1,
                command: Command::Attach,
            })
            .expect("reattach");
    }

    fn next(&mut self) -> ServiceEvent {
        let UiEvent::ServiceEvent(event) = self
            .events
            .recv_timeout(Duration::from_secs(2))
            .expect("event")
        else {
            panic!("service detached");
        };
        assert_eq!(event.seq, Seq(self.last.0 + 1), "seq must be contiguous");
        self.last = event.seq;
        event
    }

    fn until(&mut self, done: impl Fn(&ServiceEventBody) -> bool) {
        while !done(&self.next().body) {}
    }

    /// Read until the next snapshot, dropping the tick and metrics frames in front of it.
    fn snapshot(&mut self) -> auuki_protocol::SessionSnapshot {
        loop {
            if let ServiceEventBody::Snapshot(snapshot) = self.next().body {
                return snapshot;
            }
        }
    }
}

#[test]
fn a_reattach_receives_the_history_so_the_graph_can_draw_immediately() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Recording(RecordingState::Started)
    );

    for tick in 1..=3 {
        harness.power(180 + i32::try_from(tick).unwrap() * 10);
        harness.tick(tick);
    }

    harness.reattach();
    let snapshot = harness.snapshot();
    assert_eq!(snapshot.series.len(), 4);
    assert_eq!(snapshot.series[0].elapsed_s, 0.0);
    assert_eq!(snapshot.series[2].power_watts, Some(210));
    assert_eq!(
        snapshot.series.last().map(|point| point.elapsed_s),
        Some(3.0)
    );
}

#[test]
fn the_snapshot_series_is_bounded_and_keeps_the_newest_points() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    assert_eq!(
        harness.next().body,
        ServiceEventBody::Recording(RecordingState::Started)
    );

    let ticks = u64::try_from(LIVE_SERIES_LEN).unwrap() + 10;
    for tick in 1..=ticks {
        harness.power(200);
        harness.tick(tick);
    }

    harness.reattach();
    let snapshot = harness.snapshot();
    assert_eq!(
        snapshot.series.len(),
        LIVE_SERIES_LEN,
        "the series must not grow without limit"
    );
    assert_eq!(snapshot.series[0].elapsed_s, 11.0);
    assert_eq!(
        snapshot.series.last().map(|point| point.elapsed_s),
        Some(130.0)
    );
}

#[test]
fn a_stopped_recording_keeps_the_last_ride_shape_for_the_next_snapshot() {
    let mut harness = Harness::attach();
    harness.send(SessionCommand::StartRecording);
    harness.next();
    harness.power(200);
    harness.tick(1);

    harness.send(SessionCommand::StopRecording);
    harness.until(|body| matches!(body, ServiceEventBody::Recording(RecordingState::Stopped)));
    let snapshot = harness.snapshot();
    assert_eq!(snapshot.recording, RecordingState::Stopped);
    assert_eq!(snapshot.series.len(), 2, "the 0 s and 1 s samples stay");
}
