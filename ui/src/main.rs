//! Auuki's UI: a thin Rune client over the service protocol in [`protocol`].
//!
//! It owns no session state. The view draws the last [`SessionSnapshot`] the service pushed,
//! and controls queue [`UiCommand`]s into `State::outbox` until the transport lands. That is
//! the whole contract: kill this process at any frame and the service keeps running.
//!
//! `cargo run -p auuki-ui` opens the window. `--snap`/`--tree` are Rune's own flags
//! (see ui/README.md), so a headless check is one command:
//!
//! ```sh
//! cargo run -p auuki-ui -- --snap target/snap/ui.png --tree target/snap/ui.json
//! ```

#![forbid(unsafe_code)]

mod protocol;

use protocol::{
    ControlMode, ControlState, DeviceState, DeviceStatus, RecordingState, Seq, ServiceEvent,
    ServiceEventBody, SessionCommand, SessionSnapshot, Target, UiCommand, UiEvent, WorkoutState,
};
use rune::tok::{self, type_};
use rune::{AppSpec, Color, Cx, El, col, el, row, spacer, text};

#[derive(Default)]
struct State {
    /// The service's last word. `Default` is the detached view.
    session: SessionSnapshot,
    attached: bool,
    /// `seq` of the last event applied, for gap detection.
    last_seq: Option<Seq>,
    /// Set when an event arrived out of order; cleared by the next snapshot.
    needs_resync: bool,
    /// Commands waiting for a transport. Nothing drains this yet.
    outbox: Vec<UiCommand>,
}

impl State {
    fn send(&mut self, command: SessionCommand) {
        self.outbox.push(UiCommand::SendCommand(command));
    }

    /// Applies one service event. Stale (replayed) events are dropped; a gap raises the
    /// resync flag rather than letting the view drift.
    fn apply(&mut self, event: UiEvent) {
        match event {
            UiEvent::Detached => self.attached = false,
            UiEvent::ServiceEvent(event) => {
                if let Some(last) = self.last_seq {
                    if event.seq <= last {
                        return;
                    }
                    if event.seq.0 != last.0 + 1 {
                        self.needs_resync = true;
                    }
                }
                self.last_seq = Some(event.seq);
                self.attached = true;
                match event.body {
                    ServiceEventBody::Snapshot(snapshot) => {
                        self.session = snapshot;
                        self.needs_resync = false;
                    }
                    ServiceEventBody::Recording(state) => self.session.recording = state,
                    ServiceEventBody::Workout(state) => self.session.workout = state,
                    ServiceEventBody::Device(state) => self.session.device = state,
                    ServiceEventBody::Control(state) => self.session.control = state,
                    ServiceEventBody::Tick { elapsed_s } => self.session.elapsed_s = elapsed_s,
                }
            }
        }
    }
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let t = tok::theme(true);
    let live = tok::accent(4, true);
    let warn = tok::accent(3, true);

    let (device_text, device_tint) = match s.session.device.status {
        DeviceStatus::Connected => (
            s.session
                .device
                .name
                .clone()
                .unwrap_or_else(|| "Trainer".into()),
            live,
        ),
        DeviceStatus::Connecting => ("Connecting".to_owned(), warn),
        DeviceStatus::Disconnecting => ("Disconnecting".to_owned(), t.text_secondary),
        DeviceStatus::Disconnected => ("No trainer".to_owned(), t.text_secondary),
    };
    let attach_label = if s.attached {
        "service attached"
    } else {
        "service detached"
    };
    let attach_tint = if s.attached { t.text_secondary } else { warn };
    let recording_text = format!(
        "{}  {}",
        recording_label(s.session.recording),
        clock(s.session.elapsed_s)
    );
    let recording_tint = if s.session.recording == RecordingState::Started {
        live
    } else {
        t.text
    };
    let workout_tint = if s.session.workout == WorkoutState::Started {
        live
    } else {
        t.text
    };

    let status = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(text("Auuki").font(type_::TITLE).color(t.text))
        .child(text(attach_label).font(type_::LABEL).color(attach_tint));

    let device = card("Trainer", &device_text, device_tint);
    let recording = card("Recording", &recording_text, recording_tint);
    let workout = card("Workout", workout_label(s.session.workout), workout_tint);

    let control = card(
        "Target",
        &match (s.session.control.mode(), s.session.control.target) {
            (Some(mode), Some(target)) => format!("{}  {}", mode_label(mode), target_label(target)),
            _ => "No target".to_owned(),
        },
        t.text,
    );

    let recording_button = match s.session.recording {
        RecordingState::Stopped => button("record-start", "Start", SessionCommand::StartRecording),
        RecordingState::Started => button("record-pause", "Pause", SessionCommand::PauseRecording),
        RecordingState::Paused => {
            button("record-resume", "Resume", SessionCommand::ResumeRecording)
        }
    };
    let stop = button("record-stop", "Stop", SessionCommand::StopRecording);
    let connect = match s.session.device.status {
        DeviceStatus::Connected => button(
            "device-disconnect",
            "Disconnect",
            SessionCommand::DisconnectDevice,
        ),
        _ => button("device-connect", "Connect", SessionCommand::ConnectDevice),
    };
    let workout_button = match s.session.workout {
        WorkoutState::Started => button("workout-finish", "Finish", SessionCommand::FinishWorkout),
        _ => button("workout-start", "Start", SessionCommand::StartWorkout),
    };

    let controls = col()
        .w_full()
        .gap(8.0)
        .child(row().w_full().gap(8.0).child(recording_button).child(stop))
        .child(row().w_full().gap(8.0).child(workout_button).child(connect));

    let mut footer = col().w_full().gap(2.0).child(
        text(format!(
            "{} command(s) queued; no transport yet",
            s.outbox.len()
        ))
        .font(type_::MONO_CAPTION)
        .color(t.text_secondary),
    );
    if s.needs_resync {
        footer = footer.child(
            text("event gap: resync needed")
                .font(type_::MONO_CAPTION)
                .color(warn),
        );
    }

    col()
        .w_full()
        .h_full()
        .gap(12.0)
        .padding(20.0)
        .fill(t.bg)
        .child(status)
        .child(device)
        .child(recording)
        .child(workout)
        .child(control)
        .child(spacer())
        .child(controls)
        .child(footer)
}

fn card(title: &str, value: &str, value_tint: Color) -> El {
    let t = tok::theme(true);
    col()
        .w_full()
        .gap(4.0)
        .padding(12.0)
        .radius(10.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .child(text(title).font(type_::SECTION).color(t.text_secondary))
        .child(text(value).font(type_::BODY).color(value_tint))
}

fn button(key: &'static str, label: &'static str, command: SessionCommand) -> El {
    let t = tok::theme(true);
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .padding(10.0)
        .radius(8.0)
        .fill(t.control_off)
        .on_press(move |s: &mut State| s.send(command.clone()))
        .child(text(label).font(type_::LABEL).color(t.text))
}

fn recording_label(state: RecordingState) -> &'static str {
    match state {
        RecordingState::Stopped => "Stopped",
        RecordingState::Started => "Recording",
        RecordingState::Paused => "Paused",
    }
}

fn workout_label(state: WorkoutState) -> &'static str {
    match state {
        WorkoutState::Stopped => "Idle",
        WorkoutState::Started => "Started",
        WorkoutState::Done => "Done",
    }
}

fn mode_label(mode: ControlMode) -> &'static str {
    match mode {
        ControlMode::Erg => "ERG",
        ControlMode::Sim => "SIM",
        ControlMode::Resistance => "Resistance",
        ControlMode::VirtualGear => "Virtual gear",
    }
}

fn target_label(target: Target) -> String {
    match target {
        Target::Erg { watts } => format!("{watts} W"),
        Target::Sim { grade_pct } => format!("{grade_pct:.1} %"),
        Target::Resistance { level } => format!("level {level}"),
        Target::VirtualGear { gear } => format!("gear {gear}"),
    }
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

/// `--scene attached`: the shape of a live ride, for snapshots. It arrives through
/// [`State::apply`] like a real service event, so the scene exercises the subscribe path.
fn attached(s: &mut State) {
    s.apply(UiEvent::ServiceEvent(ServiceEvent {
        seq: Seq(1),
        body: ServiceEventBody::Snapshot(SessionSnapshot {
            device: DeviceState {
                status: DeviceStatus::Connected,
                name: Some("KICKR CORE 8A2F".to_owned()),
            },
            recording: RecordingState::Started,
            workout: WorkoutState::Started,
            control: ControlState {
                target: Some(Target::Erg { watts: 180 }),
            },
            elapsed_s: 754.0,
        }),
    }));
}

/// `--scene paused`: mid-workout pause.
fn paused(s: &mut State) {
    attached(s);
    s.session.recording = RecordingState::Paused;
}

/// `--scene desynced`: after a missed event, what the resync banner looks like.
fn desynced(s: &mut State) {
    attached(s);
    s.needs_resync = true;
}

fn main() {
    rune::run(AppSpec::<State> {
        scenes: &[
            ("attached", attached),
            ("paused", paused),
            ("desynced", desynced),
        ],
        ..AppSpec::new("Auuki", (420.0, 560.0), State::default, view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::ServiceEvent;

    fn event(seq: u64, body: ServiceEventBody) -> UiEvent {
        UiEvent::ServiceEvent(ServiceEvent {
            seq: Seq(seq),
            body,
        })
    }

    #[test]
    fn a_snapshot_replaces_the_view_and_clears_the_resync_flag() {
        let mut s = State::default();
        s.apply(event(1, ServiceEventBody::Tick { elapsed_s: 5.0 }));
        s.needs_resync = true;
        s.apply(event(
            2,
            ServiceEventBody::Snapshot(SessionSnapshot {
                recording: RecordingState::Started,
                elapsed_s: 9.0,
                ..SessionSnapshot::default()
            }),
        ));
        assert_eq!(s.session.recording, RecordingState::Started);
        assert_eq!(s.session.elapsed_s, 9.0);
        assert!(!s.needs_resync);
        assert!(s.attached);
        assert_eq!(s.last_seq, Some(Seq(2)));
    }

    #[test]
    fn a_gap_is_flagged_and_a_stale_event_is_dropped() {
        let mut s = State::default();
        s.apply(event(1, ServiceEventBody::Tick { elapsed_s: 1.0 }));
        s.apply(event(4, ServiceEventBody::Tick { elapsed_s: 4.0 }));
        assert!(s.needs_resync);
        s.apply(event(2, ServiceEventBody::Tick { elapsed_s: 2.0 }));
        assert_eq!(
            s.session.elapsed_s, 4.0,
            "a replayed event must not move the view back"
        );
    }

    #[test]
    fn commands_queue_in_the_outbox() {
        let mut s = State::default();
        s.send(SessionCommand::StartRecording);
        assert_eq!(
            s.outbox,
            vec![UiCommand::SendCommand(SessionCommand::StartRecording)]
        );
        s.apply(UiEvent::Detached);
        assert!(!s.attached);
    }

    #[test]
    fn the_clock_pads_minutes_and_seconds() {
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(754.9), "12:34");
        assert_eq!(clock(-3.0), "00:00");
    }
}
