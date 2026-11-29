//! Auuki's UI: a thin Rune client over the service protocol in [`protocol`].
//!
//! It owns no session state. The view draws the last [`SessionSnapshot`] the service pushed,
//! and controls queue [`UiCommand`]s into `State::outbox` until the transport lands. That is
//! the whole contract: kill this process at any frame and the service keeps running.
//!
//! The visible app is three screens, matching the mobile web app at auuki.com: Home, Settings
//! and Workouts. Which one is showing is the only view-local state machine: [`Screen`] plus
//! the pure [`tab_transition`] reducer. Every other value is read from the service snapshot.
//!
//! `cargo run -p auuki-ui` opens the window. `--snap`/`--tree` are Rune's own flags
//! (see ui/README.md), so a headless check is one command:
//!
//! ```sh
//! cargo run -p auuki-ui -- --snap target/snap/home.png --tree target/snap/home.json --scene home
//! ```

#![forbid(unsafe_code)]

pub mod protocol;

mod chart;
mod design;
mod home;
mod icons;
mod settings;
mod widgets;
mod workouts;

use protocol::{
    ControlState, DeviceState, DeviceStatus, RecordingState, Seq, ServiceEvent, ServiceEventBody,
    SessionCommand, SessionSnapshot, Target, UiCommand, UiEvent, WorkoutState,
};
use rune::{Cx, El, col};

/// The three top-level screens. `Default` is the screen the app opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Home,
    Settings,
    Workouts,
}

/// What the user did to the bottom tab bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabEvent {
    Select(Screen),
}

/// What the shell must run after a tab change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabEffect {
    /// Draw `screen` on the next frame.
    Show(Screen),
}

/// The tab state machine: a pure function of the current screen and one event. It returns the
/// next screen plus the effects the caller applies, so the transition is testable without Rune.
pub fn tab_transition(screen: Screen, event: TabEvent) -> (Screen, Vec<TabEffect>) {
    match event {
        TabEvent::Select(next) if next != screen => (next, vec![TabEffect::Show(next)]),
        TabEvent::Select(_) => (screen, Vec::new()),
    }
}

/// Applies a tab selection through [`tab_transition`] and its effects. The bottom bar's press
/// handlers call this; the reducer stays pure.
pub(crate) fn select_tab(s: &mut State, next: Screen) {
    let (mut screen, effects) = tab_transition(s.screen, TabEvent::Select(next));
    for effect in effects {
        match effect {
            TabEffect::Show(shown) => screen = shown,
        }
    }
    s.screen = screen;
}

#[derive(Default)]
pub struct State {
    /// The service's last word. `Default` is the detached view.
    session: SessionSnapshot,
    attached: bool,
    /// `seq` of the last event applied, for gap detection.
    last_seq: Option<Seq>,
    /// Set when an event arrived out of order; cleared by the next snapshot.
    needs_resync: bool,
    /// Commands waiting for a transport. Nothing drains this yet.
    outbox: Vec<UiCommand>,
    /// The visible screen. View-local; the service never sees it.
    screen: Screen,
}

impl State {
    pub(crate) fn send(&mut self, command: SessionCommand) {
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

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    // Android's edge-to-edge host reports system bars and cutouts here. Pad the
    // root so the header is not painted under the status bar (Rune's
    // dev/ANDROID.md maps system bars to Cx::safe_area()).
    let [top, right, bottom, left] = cx.safe_area();
    let bottom = bottom.max(cx.keyboard_inset());
    col()
        .w_full()
        .h_full()
        .pt(top)
        .pr(right)
        .pb(bottom)
        .pl(left)
        .fill(design::BG)
        .child(match s.screen {
            Screen::Home => home::view(s),
            Screen::Settings => settings::view(s),
            Screen::Workouts => workouts::view(s),
        })
}

/// `--scene home`: the loaded Home screen.
pub fn home_scene(s: &mut State) {
    s.screen = Screen::Home;
}

/// `--scene settings`: the Settings screen.
pub fn settings_scene(s: &mut State) {
    s.screen = Screen::Settings;
}

/// `--scene workouts`: the Workouts screen.
pub fn workouts_scene(s: &mut State) {
    s.screen = Screen::Workouts;
}

/// `--scene attached`: the shape of a live ride, for snapshots. It arrives through
/// [`State::apply`] like a real service event, so the scene exercises the subscribe path.
pub fn attached(s: &mut State) {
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
pub fn paused(s: &mut State) {
    attached(s);
    s.session.recording = RecordingState::Paused;
}

/// `--scene desynced`: after a missed event, what the resync banner looks like.
pub fn desynced(s: &mut State) {
    attached(s);
    s.needs_resync = true;
}

pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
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

    #[test]
    fn selecting_a_new_tab_moves_the_screen_and_emits_one_effect() {
        assert_eq!(
            tab_transition(Screen::Home, TabEvent::Select(Screen::Workouts)),
            (
                Screen::Workouts,
                vec![TabEffect::Show(Screen::Workouts)]
            )
        );
    }

    #[test]
    fn selecting_the_current_tab_is_a_no_op() {
        assert_eq!(
            tab_transition(Screen::Settings, TabEvent::Select(Screen::Settings)),
            (Screen::Settings, Vec::new())
        );
    }

    #[test]
    fn select_tab_applies_the_transition_to_state() {
        let mut s = State::default();
        select_tab(&mut s, Screen::Settings);
        assert_eq!(s.screen, Screen::Settings);
        select_tab(&mut s, Screen::Workouts);
        assert_eq!(s.screen, Screen::Workouts);
    }
}
