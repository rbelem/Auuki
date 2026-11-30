//! Auuki's UI: a thin Rune client over the shared protocol in [`protocol`].
//!
//! It owns no session state. The view draws the last [`SessionSnapshot`] the service pushed,
//! and controls queue [`Command`]s in `State::outbox` until [`Transport`] drains them. That is
//! the whole contract: kill this process at any frame and the service keeps running.
//!
//! The visible app is three screens, matching the mobile web app at auuki.com: Home, Settings
//! and Workouts. Which one is showing is the only view-local state machine: [`Screen`] plus
//! the pure [`tab_transition`] reducer. Every other value is read from the service snapshot.
//!
//! `cargo run -p auuki-ui` opens the window and attaches to `auuki-service` on
//! [`transport::SERVICE_ADDR`]. `--snap`/`--tree` are Rune's own flags (see ui/README.md), so
//! a headless check is one command:
//!
//! ```sh
//! cargo run -p auuki-ui -- --snap target/snap/home.png --tree target/snap/home.json --scene home
//! ```

#![forbid(unsafe_code)]

// One wire definition for both sides. The UI compiles against the shared crate, so a shape
// change is a compile error on both sides instead of a silent mismatch.
pub use auuki_protocol as protocol;

pub mod transport;

mod chart;
mod course;
mod design;
mod devices;
mod export;
mod graph;
mod home;
mod icons;
mod keys;
mod screens;
mod settings;
mod units;
mod widgets;
mod workouts;

pub(crate) use screens::select_tab;
pub use screens::{Screen, TabEffect, TabEvent, tab_transition};

use std::net::SocketAddr;

use protocol::{
    Command, DeviceInfo, RecordingState, RpcError, Seq, ServiceEvent, ServiceEventBody,
    SessionCommand, SessionSnapshot, Settings, SyncCommand, SyncSnapshot, Target,
};
use rune::{AppSpec, Cx, El, Tx, Waker, col};
use transport::{Incoming, Transport};

/// How many commands may wait for a live connection. A stuck service must not grow this
/// without bound; the oldest command is dropped first because newer targets supersede it.
const OUTBOX_LIMIT: usize = 64;

/// Seconds between reconnect attempts after a failure.
const RETRY_AFTER: f64 = 1.0;

/// The ERG target the first stepper press starts from.
pub(crate) const DEFAULT_WATTS: u16 = 180;

/// The last target the rider held in each mode. ControlState carries only the
/// active target, so switching ERG -> RESISTANCE -> ERG must return to the watts
/// the rider last chose rather than to zero. View-local by design: the service
/// owns the active target, and a fresh UI starts from the design defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TargetMemory {
    pub(crate) erg_watts: u16,
    pub(crate) resistance_level: u8,
    pub(crate) slope_pct: f32,
}

impl Default for TargetMemory {
    fn default() -> Self {
        Self {
            erg_watts: DEFAULT_WATTS,
            resistance_level: 0,
            slope_pct: 0.0,
        }
    }
}

pub struct State {
    /// The service's last word. `Default` is the detached view.
    session: SessionSnapshot,
    /// The cloud-sync state of both services, pushed whole by the service.
    sync: SyncSnapshot,
    /// True once the connected service has answered. Cleared by any transport failure.
    attached: bool,
    /// `seq` of the last event applied, for gap detection.
    last_seq: Option<Seq>,
    /// Set when a gap or a disconnect makes the view possibly stale. Cleared by a snapshot.
    needs_resync: bool,
    /// A resync is in flight; do not send another until a snapshot answers it.
    resync_in_flight: bool,
    /// The last transport failure, kept for the status line and for tests.
    last_error: Option<RpcError>,
    /// Earliest time (seconds since app start) for the next reconnect attempt.
    next_retry_at: f64,
    /// Commands waiting for a transport.
    outbox: Vec<Command>,
    /// What the adapter last listed. A scan answer, not a live link: the live links are
    /// [`SessionSnapshot::device`]; this is only the candidate list a scan returned.
    pub(crate) devices: Vec<DeviceInfo>,
    /// The visible screen. View-local; the service never sees it.
    screen: Screen,
    /// The stop control's confirmation step. View-local; the service owns the recording.
    pub(crate) stop_prompt: widgets::StopPrompt,
    /// The last export result, shown next to the controls. View-local.
    pub(crate) save_status: export::SaveStatus,
    /// An open device chooser, or Closed. The chosen slots themselves live in the snapshot.
    pub(crate) chooser: devices::Chooser,
    /// A service-reported failure (a rejected course, a refused target) to show in the strip.
    pub(crate) service_error: Option<String>,
    /// A scan is in flight; cleared by the next Devices answer, empty or not.
    pub(crate) scanning: bool,
    /// The dial values before SET, kept so a press does not wait for the service.
    pub(crate) settings_draft: settings::SettingsDraft,
    /// The last target held in each mode, so switching back restores it.
    pub(crate) target_memory: TargetMemory,
    /// The Workouts page tab, the editor draft and the last import error.
    pub(crate) workouts: workouts::WorkoutsState,
    /// The bounded live graph history the Home card draws.
    pub(crate) series: Vec<protocol::SeriesPoint>,
    /// The live connection, when one is up.
    link: Option<Transport>,
    /// Rune's waker, so the reader thread can request a frame.
    waker: Option<Waker>,
    /// The service address. Desktop and Android both use loopback.
    addr: SocketAddr,
    /// Test or host override for the loopback token. `None` re-reads the service's token file
    /// on every connect, so a restarted service is picked up without a stale secret.
    token_override: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            session: SessionSnapshot::default(),
            sync: SyncSnapshot::default(),
            attached: false,
            last_seq: None,
            needs_resync: false,
            resync_in_flight: false,
            last_error: None,
            next_retry_at: 0.0,
            outbox: Vec::new(),
            devices: Vec::new(),
            screen: Screen::Home,
            stop_prompt: widgets::StopPrompt::Idle,
            save_status: export::SaveStatus::Idle,
            chooser: devices::Chooser::Closed,
            service_error: None,
            scanning: false,
            settings_draft: settings::SettingsDraft::default(),
            target_memory: TargetMemory::default(),
            workouts: workouts::WorkoutsState::default(),
            series: Vec::new(),
            link: None,
            waker: None,
            addr: transport::SERVICE_ADDR,
            token_override: None,
        }
    }
}

impl State {
    pub(crate) fn send(&mut self, command: SessionCommand) {
        self.queue(Command::SendCommand(command));
    }

    /// Queue a cloud-sync command, such as connecting or disconnecting Strava.
    pub(crate) fn send_sync(&mut self, command: SyncCommand) {
        self.queue(Command::Sync(command));
    }

    fn queue(&mut self, command: Command) {
        if self.outbox.len() >= OUTBOX_LIMIT {
            self.outbox.remove(0);
        }
        self.outbox.push(command);
    }

    /// Drive the stop control's confirmation step. Confirming queues
    /// `StopRecording`; cancelling sends nothing. The service's `Stopped` event is the
    /// only thing that ends the recording in the view.
    pub(crate) fn ride_stop(&mut self, action: widgets::StopAction) {
        let (prompt, command) =
            widgets::stop_prompt_transition(self.stop_prompt, action, self.session.recording);
        self.stop_prompt = prompt;
        if let Some(command) = command {
            self.send(command);
        }
    }

    /// Send a target and remember it for its mode, so the next switch back to that
    /// mode restores the rider's last value.
    pub(crate) fn request_target(&mut self, target: Target) {
        self.remember_target(target);
        self.send(SessionCommand::SetTarget(target));
    }

    /// Record the value a mode should restore. A target the service reports (a
    /// controller press, another client) updates the memory too.
    pub(crate) fn remember_target(&mut self, target: Target) {
        match target {
            Target::Erg { watts } => self.target_memory.erg_watts = watts,
            Target::Resistance { level } => self.target_memory.resistance_level = level,
            Target::Sim { grade_pct } => self.target_memory.slope_pct = grade_pct,
            // Virtual gear is an OBC display value, not a target to restore.
            Target::VirtualGear { .. } => {}
        }
    }

    /// True once the service answered on the current connection.
    pub fn attached(&self) -> bool {
        self.attached
    }

    /// The service's last word. Read-only: the UI never writes it.
    pub fn session(&self) -> &SessionSnapshot {
        &self.session
    }

    /// The validated settings document the view renders.
    pub fn settings(&self) -> &Settings {
        &self.session.settings
    }

    /// The cloud-sync state the service last pushed. Read-only: the UI never writes it.
    pub fn sync(&self) -> &SyncSnapshot {
        &self.sync
    }
    /// True when the view may be stale and a resync was requested.
    pub fn needs_resync(&self) -> bool {
        self.needs_resync
    }

    /// The last transport failure, if any.
    pub fn last_error(&self) -> Option<&RpcError> {
        self.last_error.as_ref()
    }

    /// Retry the connection now instead of waiting out the backoff. The status banner is the
    /// only caller, and a headless render has no socket to retry.
    pub(crate) fn retry(&mut self) {
        self.next_retry_at = 0.0;
        if self.link.is_none() {
            self.connect(0.0);
        } else if self.needs_resync {
            self.pump(0.0);
        }
    }

    /// Point this client at `addr` and attach now. Used by the host and by tests; `pump` retries
    /// the same address after a failure.
    pub fn attach_to(&mut self, addr: SocketAddr) {
        self.addr = addr;
        if self.waker.is_none() {
            self.waker = Some(std::sync::Arc::new(|| {}));
        }
        self.connect(0.0);
    }

    /// Drain the transport, recover from a gap, and flush queued commands. Returns true when
    /// anything changed, which asks Rune for a new frame.
    pub fn pump(&mut self, now: f64) -> bool {
        let mut changed = false;

        if self.link.is_none() && self.waker.is_some() && now >= self.next_retry_at {
            self.connect(now);
            changed |= self.link.is_some();
        }

        let mut link = self.link.take();
        let mut dead = false;
        let mut detached = false;

        if let Some(transport) = link.as_mut() {
            while let Some(incoming) = transport.poll() {
                changed = true;
                match incoming {
                    Incoming::Event(event) => self.apply(event),
                    Incoming::Detached => {
                        detached = true;
                        break;
                    }
                    Incoming::Failed(error) => {
                        self.fail(error, now);
                        dead = true;
                        break;
                    }
                }
            }
        }
        if dead {
            link = None;
        }
        if detached {
            // The socket is still usable: forget the sequence and let the resync below ask
            // for a fresh snapshot.
            self.detach();
        }

        // A gap or a reconnect was observed: ask for a snapshot once. The service answers
        // Resync with a full snapshot, which clears the flag.
        if self.needs_resync && !self.resync_in_flight {
            let result = match link.as_mut() {
                Some(transport) => transport.send(&transport::resync_command(self.last_seq)),
                None => Ok(()),
            };
            match result {
                Ok(()) => {
                    self.resync_in_flight = link.is_some();
                    changed |= link.is_some();
                }
                Err(error) => {
                    self.fail(error, now);
                    link = None;
                    changed = true;
                }
            }
        }

        // Hand the service everything the rider asked for, oldest first.
        while !self.outbox.is_empty() {
            let command = self.outbox[0].clone();
            let Some(transport) = link.as_mut() else {
                break;
            };
            match transport.send(&command) {
                Ok(()) => {
                    self.outbox.remove(0);
                    changed = true;
                }
                Err(error) => {
                    self.fail(error, now);
                    link = None;
                    changed = true;
                    break;
                }
            }
        }

        self.link = link;
        changed
    }

    fn connect(&mut self, now: f64) {
        let Some(waker) = self.waker.clone() else {
            return;
        };
        // Every connection authenticates before it carries a command. Without a token the
        // service must not be reachable, so this is a failed attempt, not a silent downgrade.
        let Some(token) = self
            .token_override
            .clone()
            .or_else(|| transport::read_token(self.addr.port()))
        else {
            self.fail(RpcError::Unauthorized, now);
            return;
        };
        let mut transport = match Transport::connect(self.addr, waker) {
            Ok(transport) => transport,
            Err(error) => {
                self.fail(error, now);
                return;
            }
        };
        if let Err(error) = transport.send(&Command::Auth { token }) {
            self.fail(error, now);
            return;
        }
        // A fresh client attaches; a client that lost events resyncs, which also answers with
        // a snapshot.
        let command = if self.needs_resync {
            transport::resync_command(self.last_seq)
        } else {
            Command::Attach
        };
        match transport.send(&command) {
            Ok(()) => {
                self.link = Some(transport);
                self.resync_in_flight = true;
            }
            Err(error) => self.fail(error, now),
        }
    }

    /// The one place a connection failure is recorded. The service may have restarted, so the
    /// sequence is dropped too; the next snapshot re-establishes it.
    fn fail(&mut self, error: RpcError, now: f64) {
        self.detach();
        self.last_error = Some(error);
        self.next_retry_at = now + RETRY_AFTER;
    }

    /// Forget the subscription but keep the socket. A detached view must resync before it can
    /// trust another event, and a restarted service numbers its events from one again.
    fn detach(&mut self) {
        self.attached = false;
        self.resync_in_flight = false;
        self.needs_resync = true;
        self.last_seq = None;
    }

    /// Applies one service event. Stale (replayed) events are dropped; a gap raises the
    /// resync flag rather than letting the view drift.
    fn apply(&mut self, event: ServiceEvent) {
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
        self.last_error = None;
        match event.body {
            ServiceEventBody::Snapshot(snapshot) => {
                // A new activity starts a new save story; the old result no longer applies.
                if snapshot.activity != self.session.activity {
                    self.save_status = export::SaveStatus::Idle;
                }
                let stopped = snapshot.recording == RecordingState::Stopped;
                graph::apply_snapshot(&mut self.series, &snapshot);
                self.session = snapshot;
                if stopped {
                    self.stop_prompt = widgets::StopPrompt::Idle;
                }
                if let Some(target) = self.session.control.target {
                    self.remember_target(target);
                }
                self.needs_resync = false;
                self.resync_in_flight = false;
                self.service_error = None;
                settings::sync_draft(self);
                workouts::activity::sync_history(self);
            }
            ServiceEventBody::Recording(state) => {
                graph::recording_changed(&mut self.series, self.session.recording, state);
                self.session.recording = state;
                if state == RecordingState::Stopped {
                    self.stop_prompt = widgets::StopPrompt::Idle;
                }
            }
            ServiceEventBody::Workout(state) => self.session.workout = state,
            ServiceEventBody::Device(state) => self.session.device = state,
            // What the last scan saw. The chooser lists these; the live links stay in the
            // snapshot's device state.
            ServiceEventBody::Devices(devices) => {
                self.devices = devices;
                self.scanning = false;
            }
            ServiceEventBody::Settings(settings) => {
                self.session.settings = settings;
                settings::sync_draft(self);
            }
            // Both services at once, so the Settings card cannot show a half-updated pair.
            ServiceEventBody::Sync(sync) => self.sync = sync,
            ServiceEventBody::Control(state) => {
                if let Some(target) = state.target {
                    self.remember_target(target);
                }
                self.session.control = state;
            }
            ServiceEventBody::Tick { elapsed_s } => self.session.elapsed_s = elapsed_s,
            // A metrics sample carries the service's clock with it, so the tiles and the
            // elapsed tile stay on the same authoritative time.
            ServiceEventBody::Metrics(metrics) => {
                if self.session.recording != RecordingState::Stopped {
                    graph::apply_metrics(&mut self.series, &metrics);
                }
                self.session.elapsed_s = metrics.elapsed_s;
                self.session.metrics = Some(metrics);
            }
            // The Home lap counters that read this land with the advanced-metrics ticket.
            ServiceEventBody::Lap(_) => {}
            ServiceEventBody::Course(course) => {
                self.session.course = course;
                self.service_error = None;
            }
            // The whole library, so a selection or an import never half-updates the list.
            ServiceEventBody::Workouts(workouts) => {
                self.session.workouts = workouts;
                self.workouts.error = None;
                if self.workouts.editor.status.as_deref() == Some("SAVING") {
                    self.workouts.editor.status = Some("SAVED".to_owned());
                }
            }
            // The interval clock travels whole with the active plan.
            ServiceEventBody::WorkoutTimeline(timeline) => self.session.timeline = Some(timeline),
            // The calendar around today, whole. A failed fetch carries its message.
            ServiceEventBody::Planned(planned) => self.session.planned = planned,
            // The recorded rides, whole. The list view keeps its selection honest.
            ServiceEventBody::Activities(history) => {
                self.session.history = history;
                workouts::activity::sync_history(self);
            }
            // A trainer or workout refusal is shown on the screen that asked.
            ServiceEventBody::Error { message } => {
                self.service_error = Some(message.clone());
                if self.workouts.editor.status.as_deref() == Some("SAVING") {
                    self.workouts.editor.status = Some(message.clone());
                }
                self.workouts.error = Some(message);
            }
            // A rejected role never produced a slot. The device chooser shows the
            // typed reason in its own ticket; keep the view compiling until then.
            ServiceEventBody::DeviceRejected { .. } => {}
        }
    }
}

/// Called once by Rune before the first frame. Keeps the waker and attaches unless this is a
/// headless render, which must not depend on a live service.
pub fn setup(s: &mut State, waker: Waker) {
    // A headless render has no service and must not start one: installing the waker would let
    // poll retry a connection and paint a transport error over the scene.
    if headless() {
        return;
    }
    s.waker = Some(waker);
    s.connect(0.0);
}

/// Rune's per-frame hook: drain events, recover a gap, flush the outbox.
pub fn poll(s: &mut State, now: f64, _tx: &mut Tx) -> bool {
    s.pump(now)
}

/// `--snap`, `--tree` and `--script` render a scene with no service running, so snapshots stay
/// deterministic.
fn headless() -> bool {
    std::env::args().any(|arg| {
        arg.starts_with("--snap") || arg.starts_with("--tree") || arg.starts_with("--script")
    })
}

/// The one `AppSpec` both hosts run: desktop `main` and the Android cdylib.
pub fn app_spec() -> AppSpec<State> {
    AppSpec {
        scenes: SCENES,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(keys::on_key),
        ..AppSpec::new("Auuki", (420.0, 900.0), State::default, view)
    }
}

/// A named headless scene: Rune's AppSpec takes a slice of these.
pub type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("home", home_scene),
    ("settings", settings_scene),
    ("workouts", workouts_scene),
    ("workouts_empty", workouts_empty_scene),
    ("editor", editor_scene),
    ("attached", attached),
    ("paused", paused),
    ("finished", finished),
    ("desynced", desynced),
];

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

mod scenes;
pub use scenes::{
    attached, clock, desynced, editor_scene, finished, home_scene, paused, settings_scene,
    workouts_empty_scene, workouts_scene,
};

#[cfg(test)]
mod tests;
