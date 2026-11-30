//! The authoritative service core and its TCP front end.
//!
//! One thread owns the session and applies every command in order. Client
//! threads only translate frames to messages and back, so the authoritative
//! state is never shared. The 1-second clock is a separate thread: ticks and
//! state updates continue whether or not a UI is attached.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use auuki_domain::physics::Model;
use auuki_fit as fit;

use auuki_ble::ControlMessage;

use crate::metrics::SensorReading;
use crate::radio::{RadioRequest, Radios};
use crate::rpc::{
    Command, ControlState, DeviceInfo, DeviceRole, DeviceState, LapSummary, Metrics, RpcError, Seq,
    ServiceEventBody, SessionCommand, Settings, SettingsPatch, SyncSnapshot, UiEvent,
};
use crate::session::{transition, Effect, Event, Session, WatchStatus};
use crate::settings as settings_doc;
use crate::state::{
    load_session, recording, recording_effect, resolved_power, sample, unix_seconds, workout,
};
use crate::stats::{RideStats, StatsSample};
use crate::sync::runtime::Request as SyncRequest;

mod control;
mod links;
mod publish;
mod ride;
mod runner;
mod sync_wire;
mod workout;

pub use runner::{run_core, run_core_with, run_core_with_radio, run_core_with_sync};

/// Files the process owns. The core takes them as data, so only `main` reads
/// the environment and a test picks its own temp paths.
#[derive(Clone, Debug, Default)]
pub struct Paths {
    /// Session snapshot, rewritten on every change.
    pub state: Option<PathBuf>,
    /// Finished activity, written when a recording stops.
    pub fit: Option<PathBuf>,
    /// Protected credential directory. `None` runs the core with no cloud sync, which is
    /// what unit tests and a build without a Strava app want.
    pub credentials: Option<PathBuf>,
    /// Directory holding the `.zwo` workout library. `None` runs with an empty
    /// library, so a test with no files has an honest empty state.
    pub workouts: Option<PathBuf>,
}

/// Everything that can reach the core, from any thread.
///
/// A live metrics sample is a few hundred bytes and a transient message, not a
/// value held in a collection, so the size difference is not worth an allocation
/// on every 1 Hz sensor report.
#[allow(clippy::large_enum_variant)]
pub enum CoreMsg {
    /// A client socket opened. It starts detached, like the model's Absent UI.
    Connected {
        id: u64,
        tx: Sender<UiEvent>,
        attached: Arc<AtomicBool>,
    },
    /// A decoded command from a client.
    Client { id: u64, command: Command },
    /// A client socket closed.
    Disconnected { id: u64 },
    /// The 1-second clock fired.
    Tick { tick: u64 },
    /// Stop the core loop and drop every subscriber. The process keeps running.
    Shutdown,
    /// A decoded trainer power sample in watts, from the trainer thread.
    /// Applied as `Event::PowerSample`, so auto-pause, auto-resume and auto-start
    /// run on live data without the transport knowing the session exists.
    PowerSample(i32),
    /// One coherent live sample from the sensor transport. Stored for the next
    /// snapshot and broadcast to every attached client.
    Metrics(Metrics),
    /// One 1 Hz report from a role link, tagged with the role that produced it.
    /// Merged with the other live readings by `metrics::resolve`.
    SensorSample(SensorReading),
    /// Button input from a controller role link. The core still owns the mode and
    /// watch status, so it turns this into session commands.
    SensorControl(ControlMessage),
    /// A role link came up. `name` is what the device advertised.
    SensorConnected { id: String, name: String },
    /// A role link is down. The other links and the trainer stay as they were.
    SensorDisconnected { id: String },
    /// The adapter's scan result, in the order it was seen. An empty list is a real
    /// answer, not an error.
    Devices(Vec<DeviceInfo>),
    /// A trainer link came up and its services are set up. `name` is what the device
    /// advertised.
    DeviceConnected { name: String },
    /// The trainer link is down: the rider disconnected, the connection failed, or
    /// the bounded reconnects were exhausted.
    DeviceDisconnected,
    /// The sync worker reported its whole state. Publishes only on a real change.
    SyncSnapshot(SyncSnapshot),
    /// The trainer refused a control write, or could not express the target.
    TargetRefused(String),
}

struct Subscriber {
    tx: Sender<UiEvent>,
    attached: Arc<AtomicBool>,
}

/// The domain session plus the parts of the wire state the model does not carry:
/// the trainer link, the rider's target and the recording clock.
struct Core {
    session: Session,
    device: DeviceState,
    control: ControlState,
    elapsed_s: f64,
    metrics: Option<Metrics>,
    seq: Seq,
    subscribers: HashMap<u64, Subscriber>,
    /// Some while a ride is recorded. The FIT writer only exists between a
    /// start and the stop that finalises it.
    ride: Option<Ride>,
    /// The latest clock tick. A recorder event lands on this tick, so its
    /// timestamp never overtakes a sample the core has already written.
    last_tick: u64,
    fit_path: Option<PathBuf>,
    state_path: Option<PathBuf>,
    /// The rider's settings document, and the file it is rewritten to.
    settings: Settings,
    settings_path: Option<PathBuf>,
    /// The resistance model built from the document's mass. Used for a Sim target when no
    /// speed sensor supplies a speed.
    physics: Model,
    /// The trainer and role-link threads, or `None` in a build without a radio.
    radio: Option<Radios>,
    /// The last report from each role link, keyed by role. Replaced on every report
    /// and dropped when its link goes, so a silent sensor keeps no stale value alive.
    readings: HashMap<DeviceRole, SensorReading>,
    /// The last scan the adapter answered. Re-published to a client that asks while
    /// a link is up, because the adapter cannot scan and pump at the same time.
    devices: Vec<DeviceInfo>,
    /// The FIT file from the last stop that finished a ride. Kept so a client that
    /// attaches or resyncs after the stop can still offer to export it.
    activity: Option<PathBuf>,
    /// The sync worker's queue, or `None` when this core runs without cloud sync.
    sync: Option<std::sync::mpsc::SyncSender<SyncRequest>>,
    /// The last sync state, so an attaching client starts from it.
    sync_state: SyncSnapshot,
    /// Distance and altitude integrated from the resolved speed.
    path: crate::ride::RidePath,
    /// Recording-wide and lap statistics, accumulated once per started second.
    stats: RideStats,
    /// Laps closed in the open recording, newest last.
    laps: Vec<LapSummary>,
    /// Moving seconds at which the current interval and lap began.
    interval_started_s: f64,
    lap_started_s: f64,
    /// The workout files and the selected plan.
    workouts: crate::workout::Library,
    /// The interval clock of the selected workout while it is being ridden.
    timeline: Option<crate::workout::Timeline>,
}

/// An open recording plus the clock its samples are stamped with.
/// The recorder needs absolute FIT timestamps, while the service's own clock is
/// the 1-second tick. A ride therefore keeps the wall clock it started at and
/// the tick number: every later stamp is start plus ticks elapsed. That keeps
/// the file monotonic across a pause without reading the wall clock again, and
/// lets a test drive a whole ride without sleeping.
struct Ride {
    recorder: fit::Recorder,
    started_at: fit::Timestamp,
    started_tick: u64,
}

impl Ride {
    fn at(&self, tick: u64) -> fit::Timestamp {
        self.started_at
            .plus(tick.saturating_sub(self.started_tick) as u32)
    }
}

impl Core {
    fn new(
        paths: Paths,
        radio: Option<Radios>,
        sync: Option<std::sync::mpsc::SyncSender<SyncRequest>>,
    ) -> Self {
        let mut session = match paths.state.as_deref() {
            Some(path) => load_session(path),
            None => Session::new(),
        };
        let settings_path = paths.state.as_deref().map(settings_doc::path_beside);
        let settings = settings_path
            .as_deref()
            .map(settings_doc::load)
            .unwrap_or_default();
        settings_doc::apply_to_session(&mut session, &settings);
        let physics = settings_doc::physics_model(&settings);
        Self {
            session,
            device: DeviceState::default(),
            control: ControlState::default(),
            elapsed_s: 0.0,
            metrics: None,
            seq: Seq(0),
            subscribers: HashMap::new(),
            ride: None,
            last_tick: 0,
            fit_path: paths.fit,
            state_path: paths.state,
            settings,
            settings_path,
            physics,
            radio,
            readings: HashMap::new(),
            devices: Vec::new(),
            activity: None,
            sync,
            sync_state: SyncSnapshot::default(),
            path: crate::ride::RidePath::new(),
            stats: RideStats::new(),
            laps: Vec::new(),
            interval_started_s: 0.0,
            lap_started_s: 0.0,
            workouts: crate::workout::Library::load(paths.workouts),
            timeline: None,
        }
    }

    fn handle(&mut self, msg: CoreMsg) {
        match msg {
            CoreMsg::Connected { id, tx, attached } => {
                self.subscribers.insert(id, Subscriber { tx, attached });
            }
            CoreMsg::Client { id, command } => self.handle_command(id, command),
            CoreMsg::Disconnected { id } => {
                self.subscribers.remove(&id);
            }
            CoreMsg::Shutdown => {}
            CoreMsg::Tick { tick } => self.on_tick(tick),
            CoreMsg::PowerSample(power) => {
                self.trainer_power(power);
                self.step(Event::PowerSample(power));
            }
            CoreMsg::Metrics(metrics) => self.set_metrics(metrics),
            CoreMsg::SensorSample(reading) => self.sensor_sample(reading),
            CoreMsg::SensorControl(control) => self.sensor_control(control),
            CoreMsg::SensorConnected { id, name } => self.link_connected(&id, name),
            CoreMsg::SensorDisconnected { id } => self.link_disconnected(&id),
            CoreMsg::Devices(devices) => {
                self.devices = devices.clone();
                self.publish(ServiceEventBody::Devices(devices));
            }
            CoreMsg::DeviceConnected { name } => self.on_device_connected(name),
            CoreMsg::DeviceDisconnected => self.trainer_disconnected(),
            CoreMsg::SyncSnapshot(snapshot) => self.set_sync(snapshot),
            CoreMsg::TargetRefused(message) => self.report_error(message),
        }
    }

    /// Store and broadcast a live sample. The service owns the clock, distance,
    /// slope, gear and statistics, so those are rewritten here whatever the sender
    /// counted.
    fn set_metrics(&mut self, mut metrics: Metrics) {
        metrics.elapsed_s = self.elapsed_s;
        self.decorate(&mut metrics);
        self.metrics = Some(metrics);
        self.publish(ServiceEventBody::Metrics(metrics));
    }

    fn on_tick(&mut self, tick: u64) {
        self.last_tick = tick;
        eprintln!(
            "tick={} seq={} watch={:?} workout={:?} interval={} subscribers={}",
            tick,
            self.seq.0,
            self.session.watch_status,
            self.session.workout_status,
            self.session.interval_index,
            self.attached_count()
        );
        // The service counts time. A client never does, and a stopped recording
        // does not advance the displayed clock.
        if self.session.watch_status != WatchStatus::Started {
            return;
        }
        self.elapsed_s += 1.0;

        // The odometer and the statistics advance on the same started second the
        // recorder writes, so the FIT record and the live numbers share one source.
        let base = self.metrics.unwrap_or_default();
        let speed_mps = base.speed_kph.map(|kph| kph / 3.6);
        let slope = self.active_slope();
        self.path.advance(speed_mps, slope, 1.0);
        self.stats.record(StatsSample {
            // The resolved power is what the FIT record carries, including the
            // trainer fallback, so the averages agree with the file.
            power_watts: Some(resolved_power(Some(base), &self.session)),
            heart_rate_bpm: base.heart_rate_bpm,
            cadence_rpm: base.cadence_rpm,
        });

        // Decorate before sampling: the FIT record and the live event then carry the
        // same distance, slope and statistics for this second.
        let mut live = base;
        live.elapsed_s = self.elapsed_s;
        self.decorate(&mut live);
        self.metrics = Some(live);

        let rr_interval_s = self.rr_interval_s();
        let sample = sample(
            &self.session,
            Some(live),
            &rr_interval_s,
            self.path.altitude_m(),
            slope,
        );
        if let Some(ride) = self.ride.as_mut() {
            let at = ride.at(tick);
            ride.recorder.tick(at, sample);
        }
        // The workout clock follows the same started second the recorder wrote, so
        // its interval boundary and the FIT record share one clock.
        self.advance_workout();
        let elapsed_s = self.elapsed_s;
        self.publish(ServiceEventBody::Tick { elapsed_s });
        // The statistics are 1 Hz values; publish the coherent sample after the
        // tick so an existing client still sees the clock first.
        self.publish(ServiceEventBody::Metrics(live));
    }

    fn handle_command(&mut self, id: u64, command: Command) {
        match command {
            // Authentication is checked by the reader thread before a command reaches the
            // core. A second Auth on an authenticated connection is ignored.
            Command::Auth { .. } => {}
            Command::Attach | Command::Resync { .. } => {
                self.set_attached(id, true);
                let snapshot = self.snapshot();
                self.publish(ServiceEventBody::Snapshot(snapshot));
                // The session snapshot has no sync field, so a fresh client also needs the
                // current cloud state. Send it only when there is something to say: a
                // disconnected pair is the UI's default and does not earn a frame.
                if self.sync_state != SyncSnapshot::default() {
                    let sync = self.sync_state.clone();
                    self.publish(ServiceEventBody::Sync(sync));
                }
                // The snapshot already carries the library; the explicit event keeps
                // the "published on attach" contract and lets a client that missed the
                // snapshot rebuild the list without a resync. An empty library needs no
                // second frame, so an attach stays one snapshot for a rider with no files.
                let workouts = self.workouts.wire();
                if !workouts.workouts.is_empty() {
                    self.publish(ServiceEventBody::Workouts(workouts));
                }
            }
            Command::Detach => self.set_attached(id, false),
            Command::Sync(command) => {
                if self.is_attached(id) {
                    self.apply_sync(command);
                } else {
                    eprintln!("client {id}: {}", RpcError::NotAttached);
                }
            }
            Command::SendCommand(command) => {
                if self.is_attached(id) {
                    self.apply(command);
                } else {
                    // A command before attach is a client bug. The connection stays
                    // open so the client can attach and retry.
                    eprintln!("client {id}: {}", RpcError::NotAttached);
                }
            }
        }
    }

    /// Translate a wire command into the domain reducer and publish what changed.
    fn apply(&mut self, command: SessionCommand) {
        match command {
            SessionCommand::StartRecording => self.step(Event::UiWatchStart),
            SessionCommand::PauseRecording => self.step(Event::UiWatchPause),
            SessionCommand::ResumeRecording => self.step(Event::UiWatchResume),
            SessionCommand::StopRecording => {
                let was_recording = self.session.watch_status != WatchStatus::Stopped;
                self.step(Event::UiWatchStop);
                // The final lap closes with the ride, exactly as the FIT recorder
                // closes it, and the odometer returns to zero for the next ride.
                if was_recording && self.session.watch_status == WatchStatus::Stopped {
                    self.close_lap(false);
                    self.path.reset();
                    self.stats.reset();
                }
                // The recording's clock ends with it. Publishing a snapshot is how a
                // client learns the new elapsed time and the finished activity's path:
                // Tick only fires while running.
                if was_recording {
                    self.elapsed_s = 0.0;
                    self.interval_started_s = 0.0;
                    self.lap_started_s = 0.0;
                    self.timeline = None;
                    if let Some(mut metrics) = self.metrics {
                        self.decorate(&mut metrics);
                        self.metrics = Some(metrics);
                    }
                    let snapshot = self.snapshot();
                    self.publish(ServiceEventBody::Snapshot(snapshot));
                }
            }
            SessionCommand::StartWorkout => self.start_workout(),
            SessionCommand::FinishWorkout => self.finish_workout(),
            SessionCommand::Lap => self.mark_lap(),
            SessionCommand::PreviousInterval => self.previous_interval(),
            SessionCommand::NextInterval => self.next_interval(),
            SessionCommand::SelectWorkout { id } => self.select_workout(&id),
            SessionCommand::LoadWorkout { name, contents } => self.load_workout(&name, &contents),
            SessionCommand::SaveWorkout(draft) => self.save_workout(&draft),
            // Device commands are hardware, not session state: the core records the
            // intent and the trainer thread does the work.
            SessionCommand::ConnectDevice => self.connect(RadioRequest::ConnectFirst),
            SessionCommand::ConnectDeviceById(id) => self.connect(RadioRequest::Connect(id)),
            SessionCommand::DisconnectDevice => self.disconnect(),
            SessionCommand::ConnectDeviceWithRole { id, role } => self.connect_role(id, role),
            SessionCommand::DisconnectDeviceById(id) => self.disconnect_id(&id),
            SessionCommand::ScanDevices => self.scan(),
            // The rider's target is the control state; the matching mode is derived
            // from the target, so a power and a slope target cannot both be held.
            SessionCommand::SetTarget(target) => self.set_control_target(target),
            SessionCommand::SetControlLock { locked } => self.set_control_lock(locked),
            SessionCommand::UpdateSettings(patch) => self.update_settings(patch),
        }
    }

    /// Merge a patch over the current document, validate the result, then replace it. An
    /// invalid patch is logged and dropped whole, so the previous document stays in force.
    /// The reducer's two switches follow the document, and the physics model follows its mass.
    fn update_settings(&mut self, patch: SettingsPatch) {
        let next = patch.apply(&self.settings);
        if let Err(error) = next.validate() {
            eprintln!("settings patch rejected: {error}");
            return;
        }
        if next == self.settings {
            return;
        }
        self.settings = next;
        settings_doc::apply_to_session(&mut self.session, &self.settings);
        self.physics = settings_doc::physics_model(&self.settings);
        self.persist_settings();
        // The reducer's flags changed, so the persisted session must agree with them.
        self.persist();
        self.publish(ServiceEventBody::Settings(self.settings.clone()));
    }

    fn persist_settings(&self) {
        let Some(path) = &self.settings_path else {
            return;
        };
        if let Err(error) = settings_doc::persist(path, &self.settings) {
            eprintln!("persist settings failed: {error}");
        }
    }

    /// The only place the authoritative session changes.
    fn step(&mut self, event: Event) {
        let (next, effects) = transition(self.session.clone(), event);
        if next == self.session {
            return;
        }

        let was_recording = self.session.watch_status;
        let was_workout = self.session.workout_status;
        let was_stopped = was_recording == WatchStatus::Stopped;
        let interval_index = self.session.interval_index;
        self.session = next;

        // A fresh recording begins all derived ride state at zero. The reducer
        // already decided the transition; this is the shell's bookkeeping.
        if was_stopped && self.session.watch_status == WatchStatus::Started {
            self.begin_ride();
        }
        if interval_index != self.session.interval_index {
            self.interval_started_s = self.elapsed_s;
        }

        self.run_effects(effects, was_recording);

        if was_recording != self.session.watch_status {
            let recording = recording(self.session.watch_status);
            self.publish(ServiceEventBody::Recording(recording));
        }
        if was_workout != self.session.workout_status {
            let workout = workout(self.session.workout_status);
            self.publish(ServiceEventBody::Workout(workout));
        }
    }

    fn run_effects(&mut self, effects: Vec<Effect>, from: WatchStatus) {
        let to = self.session.watch_status;
        for effect in effects {
            if let Some(recording) = recording_effect(&effect, from, to, self.recording_time()) {
                self.apply_recording(recording);
            }
            match effect {
                // Idempotent snapshot write: temp file then rename.
                Effect::Persist => self.persist(),
                // The recorder above learns when to count.
                Effect::StartTimer | Effect::StopTimer => {}
                // The trainer follows the reducer's mode. A done workout returns
                // it to simulation; a step re-sends the target the reducer chose.
                Effect::SetControlMode(mode) => self.apply_control_mode(mode),
                // Recording and notification subscribers observe these.
                Effect::DispatchEvent(_) => {}
            }
        }
    }

    /// The time a recording effect is stamped with: the ride clock if one is
    /// open, otherwise the wall clock that opens the next ride.
    fn recording_time(&self) -> fit::Timestamp {
        match &self.ride {
            Some(ride) => ride.at(self.last_tick),
            None => fit::Timestamp::from_unix(unix_seconds()),
        }
    }

    /// Route one recording effect to the open recorder, opening a ride on the
    /// start and landing the file on the stop.
    fn apply_recording(&mut self, effect: fit::Effect) {
        if self.ride.is_none() {
            let fit::Effect::Started(at) = effect else {
                return;
            };
            self.ride = Some(Ride {
                recorder: if self.settings.ftp_watts > 0 {
                    fit::Recorder::with_threshold_power(self.settings.ftp_watts)
                } else {
                    fit::Recorder::new()
                },
                started_at: at,
                started_tick: self.last_tick,
            });
        }

        let finished = self
            .ride
            .as_mut()
            .and_then(|ride| ride.recorder.apply(effect));
        if let Some(activity) = finished {
            self.ride = None;
            self.write_fit(activity);
        }
    }

    /// Mark a lap in the open recording. A button press is a rider action, so it
    /// closes the current lap at the core's tick exactly as a UI lap would.
    fn mark_lap(&mut self) {
        let Some(at) = self.ride.as_ref().map(|ride| ride.at(self.last_tick)) else {
            return;
        };
        if let Some(ride) = self.ride.as_mut() {
            ride.recorder.apply(fit::Effect::Lap(at));
        }
        self.close_lap(true);
        self.publish_timeline();
    }

    /// Encode the finished activity and land it atomically, like persist().
    /// The path is optional, so a core with no destination still records.
    ///
    /// The path is private to the app, so the failure branch never logs it: a
    /// log line can outlive the process, and the rider cannot act on a path.
    fn write_fit(&mut self, activity: fit::Activity) {
        // A failed stop must not leave the previous activity looking finished.
        self.activity = None;
        let Some(path) = self.fit_path.clone() else {
            return;
        };
        let temp = path.with_extension("tmp");
        match std::fs::write(&temp, activity.encode()).and_then(|_| std::fs::rename(&temp, &path)) {
            Ok(()) => {
                self.activity = Some(path.clone());
                // The file is on disk; hand the path to the worker so it rereads the bytes
                // at upload time (the dbe6bc8 upload-race fix). The path is never logged.
                self.request_sync(SyncRequest::Upload(path));
            }
            Err(error) => eprintln!("fit write failed: {error}"),
        }
    }
}
