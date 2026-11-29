//! The authoritative service core and its TCP front end.
//!
//! One thread owns the session and applies every command in order. Client
//! threads only translate frames to messages and back, so the authoritative
//! state is never shared. The 1-second clock is a separate thread: ticks and
//! state updates continue whether or not a UI is attached.

use std::collections::HashMap;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::radio::RadioRequest;
use crate::rpc::{
    read_frame, write_frame, Command, ControlState, DeviceInfo, DeviceState, DeviceStatus,
    Metrics, RecordingState, RpcError, Seq, ServiceEvent, ServiceEventBody, SessionCommand,
    SessionSnapshot, UiEvent, WorkoutState,
};
use crate::session::{transition, Effect, Event, Session, WatchStatus, WorkoutStatus};

/// Everything that can reach the core, from any thread.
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
    /// The adapter's scan result, in the order it was seen. An empty list is a real
    /// answer, not an error.
    Devices(Vec<DeviceInfo>),
    /// A trainer link came up and its services are set up. `name` is what the device
    /// advertised.
    DeviceConnected { name: String },
    /// The trainer link is down: the rider disconnected, the connection failed, or
    /// the bounded reconnects were exhausted.
    DeviceDisconnected,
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
    state_path: Option<PathBuf>,
    /// The trainer thread, or `None` in a build without a radio.
    radio: Option<Sender<RadioRequest>>,
    /// The last scan the adapter answered. Re-published to a client that asks while
    /// a link is up, because the adapter cannot scan and pump at the same time.
    devices: Vec<DeviceInfo>,
}

impl Core {
    fn new(state_path: Option<PathBuf>, radio: Option<Sender<RadioRequest>>) -> Self {
        Self {
            session: Session::new(),
            device: DeviceState::default(),
            control: ControlState::default(),
            elapsed_s: 0.0,
            metrics: None,
            seq: Seq(0),
            subscribers: HashMap::new(),
            state_path,
            radio,
            devices: Vec::new(),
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
                self.record_power(power);
                self.step(Event::PowerSample(power));
            }
            CoreMsg::Metrics(metrics) => self.set_metrics(metrics),
            CoreMsg::Devices(devices) => {
                self.devices = devices.clone();
                self.publish(ServiceEventBody::Devices(devices));
            }
            CoreMsg::DeviceConnected { name } => self.on_device_connected(name),
            CoreMsg::DeviceDisconnected => self.set_device(DeviceState::default()),
        }
    }

    /// Store and broadcast a live sample. The service owns the clock, so the
    /// sample carries the core's elapsed time regardless of what the sender
    /// counted.
    fn set_metrics(&mut self, mut metrics: Metrics) {
        metrics.elapsed_s = self.elapsed_s;
        self.metrics = Some(metrics);
        self.publish(ServiceEventBody::Metrics(metrics));
    }

    /// A power sample is also the power the view shows. The session reducer still
    /// owns auto-pause and auto-start; this only mirrors the same number into the
    /// metrics stream so the Home tile tracks a live ride.
    fn record_power(&mut self, power: i32) {
        let mut metrics = self.metrics.unwrap_or_default();
        metrics.power_watts = Some(power);
        metrics.elapsed_s = self.elapsed_s;
        self.metrics = Some(metrics);
        self.publish(ServiceEventBody::Metrics(metrics));
    }

    fn on_tick(&mut self, tick: u64) {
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
        if let Some(metrics) = self.metrics.as_mut() {
            metrics.elapsed_s = self.elapsed_s;
        }
        let elapsed_s = self.elapsed_s;
        self.publish(ServiceEventBody::Tick { elapsed_s });
    }

    fn handle_command(&mut self, id: u64, command: Command) {
        match command {
            Command::Attach | Command::Resync { .. } => {
                self.set_attached(id, true);
                let snapshot = self.snapshot();
                self.publish(ServiceEventBody::Snapshot(snapshot));
            }
            Command::Detach => self.set_attached(id, false),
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
                self.step(Event::UiWatchStop);
                // The recording's clock ends with it. Publishing a snapshot is how a
                // client learns the new elapsed time: Tick only fires while running.
                if self.elapsed_s != 0.0 {
                    self.elapsed_s = 0.0;
                    if let Some(metrics) = self.metrics.as_mut() {
                        metrics.elapsed_s = 0.0;
                    }
                    let snapshot = self.snapshot();
                    self.publish(ServiceEventBody::Snapshot(snapshot));
                }
            }
            SessionCommand::StartWorkout => self.step(Event::UiWorkoutStart),
            SessionCommand::FinishWorkout => self.step(Event::WorkoutDone),
            // Device commands are hardware, not session state: the core records the
            // intent and the trainer thread does the work.
            SessionCommand::ConnectDevice => self.connect(RadioRequest::ConnectFirst),
            SessionCommand::ConnectDeviceById(id) => self.connect(RadioRequest::Connect(id)),
            SessionCommand::DisconnectDevice => self.disconnect(),
            SessionCommand::ScanDevices => self.scan(),
            // The rider's target is the control state; the matching mode is derived
            // from the target, so a power and a slope target cannot both be held.
            SessionCommand::SetTarget(target) => {
                self.control = ControlState {
                    target: Some(target),
                };
                self.publish(ServiceEventBody::Control(self.control));
            }
        }
    }

    /// Ask the adapter to connect. A build without a radio says so instead of
    /// leaving the client on a spinner.
    fn connect(&mut self, request: RadioRequest) {
        if self.radio.is_none() {
            eprintln!("connect refused: this build has no trainer radio");
            self.publish(ServiceEventBody::Device(DeviceState::default()));
            return;
        }
        self.set_device(DeviceState {
            status: DeviceStatus::Connecting,
            name: None,
        });
        if !self.request_radio(request) {
            self.set_device(DeviceState::default());
        }
    }

    fn disconnect(&mut self) {
        if self.device.status == DeviceStatus::Disconnected {
            return;
        }
        let name = self.device.name.clone();
        self.set_device(DeviceState {
            status: DeviceStatus::Disconnecting,
            name,
        });
        if !self.request_radio(RadioRequest::Disconnect) {
            self.set_device(DeviceState::default());
        }
    }

    fn scan(&mut self) {
        if self.device.status != DeviceStatus::Disconnected {
            let devices = self.devices.clone();
            self.publish(ServiceEventBody::Devices(devices));
            return;
        }
        if !self.request_radio(RadioRequest::Scan) {
            // No radio in this build: an empty list is the honest answer.
            self.publish(ServiceEventBody::Devices(Vec::new()));
        }
    }

    /// A link that came up after the rider cancelled it is closed, not adopted: the
    /// core owns the intent, so the radio converges on it instead of resurrecting a
    /// connection the rider ended.
    fn on_device_connected(&mut self, name: String) {
        match self.device.status {
            // A reconnect of a link the core already believes in changes nothing
            // visible: the name is the same and the status stays Connected.
            DeviceStatus::Connecting | DeviceStatus::Connected => {
                self.set_device(DeviceState {
                    status: DeviceStatus::Connected,
                    name: Some(name),
                });
            }
            DeviceStatus::Disconnecting | DeviceStatus::Disconnected => {
                eprintln!("trainer connected after the rider left; closing it");
                let _ = self.request_radio(RadioRequest::Disconnect);
            }
        }
    }

    /// Replace the device state, publishing only when it changed.
    fn set_device(&mut self, device: DeviceState) {
        if device == self.device {
            return;
        }
        self.device = device;
        self.publish(ServiceEventBody::Device(self.device.clone()));
    }

    fn request_radio(&self, request: RadioRequest) -> bool {
        let Some(radio) = &self.radio else {
            return false;
        };
        if let Err(error) = radio.send(request) {
            eprintln!("trainer thread is gone: {error}");
            return false;
        }
        true
    }

    /// The only place the authoritative session changes.
    fn step(&mut self, event: Event) {
        let (next, effects) = transition(self.session.clone(), event);
        if next == self.session {
            return;
        }

        let was_recording = self.session.watch_status;
        let was_workout = self.session.workout_status;
        self.session = next;
        self.run_effects(effects);

        if was_recording != self.session.watch_status {
            let recording = recording(self.session.watch_status);
            self.publish(ServiceEventBody::Recording(recording));
        }
        if was_workout != self.session.workout_status {
            let workout = workout(self.session.workout_status);
            self.publish(ServiceEventBody::Workout(workout));
        }
    }

    fn run_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                // Idempotent snapshot write: temp file then rename.
                Effect::Persist => self.persist(),
                // The clock always runs; a recorder learns when to count.
                Effect::StartTimer | Effect::StopTimer => {}
                // Trainer link lands with the BLE slice.
                Effect::SetControlMode(_) => {}
                // Recording and notification subscribers observe these.
                Effect::DispatchEvent(_) => {}
            }
        }
    }

    fn persist(&self) {
        let Some(path) = &self.state_path else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&self.session) else {
            return;
        };
        let temp = path.with_extension("tmp");
        if let Err(error) = std::fs::write(&temp, bytes).and_then(|_| std::fs::rename(&temp, path))
        {
            eprintln!("persist failed: {error}");
        }
    }

    fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            device: self.device.clone(),
            recording: recording(self.session.watch_status),
            workout: workout(self.session.workout_status),
            control: self.control,
            elapsed_s: self.elapsed_s,
            metrics: self.metrics,
        }
    }

    fn is_attached(&self, id: u64) -> bool {
        self.subscribers
            .get(&id)
            .map(|sub| sub.attached.load(Ordering::Relaxed))
            .unwrap_or(false)
    }

    fn set_attached(&self, id: u64, attached: bool) {
        if let Some(sub) = self.subscribers.get(&id) {
            sub.attached.store(attached, Ordering::Relaxed);
        }
    }

    fn attached_count(&self) -> usize {
        self.subscribers
            .values()
            .filter(|sub| sub.attached.load(Ordering::Relaxed))
            .count()
    }

    /// Number one authoritative change and send it to every attached client. A
    /// snapshot is broadcast too, so every client's `seq` stays contiguous; a
    /// client that receives an extra snapshot is simply resynchronised.
    fn publish(&mut self, body: ServiceEventBody) {
        self.seq = Seq(self.seq.0 + 1);
        let event = ServiceEvent {
            seq: self.seq,
            body,
        };
        self.broadcast(UiEvent::ServiceEvent(event));
    }

    fn broadcast(&mut self, frame: UiEvent) {
        let dead: Vec<u64> = self
            .subscribers
            .iter()
            .filter(|(_, sub)| sub.attached.load(Ordering::Relaxed))
            .filter_map(|(id, sub)| sub.tx.send(frame.clone()).err().map(|_| *id))
            .collect();
        for id in dead {
            self.subscribers.remove(&id);
        }
    }
}

fn recording(status: WatchStatus) -> RecordingState {
    match status {
        WatchStatus::Stopped => RecordingState::Stopped,
        WatchStatus::Started => RecordingState::Started,
        WatchStatus::Paused => RecordingState::Paused,
    }
}

fn workout(status: WorkoutStatus) -> WorkoutState {
    match status {
        WorkoutStatus::WStopped => WorkoutState::Stopped,
        WorkoutStatus::WStarted => WorkoutState::Started,
        WorkoutStatus::WDone => WorkoutState::Done,
    }
}

/// Run the core loop on the calling thread. Returns only if every sender is
/// gone, which means every thread feeding it has stopped.
///
/// `radio` is the trainer thread's handle, or `None` when the build has no radio.
pub fn run_core(
    inbox: Receiver<CoreMsg>,
    state_path: Option<PathBuf>,
    radio: Option<Sender<RadioRequest>>,
) {
    let mut core = Core::new(state_path, radio);
    while let Ok(msg) = inbox.recv() {
        if matches!(msg, CoreMsg::Shutdown) {
            break;
        }
        core.handle(msg);
    }
}

/// Accept connections until `stop` is set. Each client gets a reader and a writer thread.
///
/// The loop blocks in `accept`, so a stopper sets the flag and then connects to its own
/// address once: the pending connection wakes the loop, which sees the flag and closes the
/// listener. That releases the port before a restart binds it.
pub fn spawn_acceptor(
    listener: TcpListener,
    inbox: SyncSender<CoreMsg>,
    stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("auuki-accept".to_string())
        .spawn(move || {
            let mut next_id = 1u64;
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                match stream {
                    Ok(stream) => {
                        spawn_client(next_id, stream, inbox.clone());
                        next_id += 1;
                    }
                    Err(error) => {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        eprintln!("accept failed: {error}");
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }
            drop(listener);
        })
        .expect("spawn accept thread")
}

fn spawn_client(id: u64, stream: TcpStream, inbox: SyncSender<CoreMsg>) {
    let _ = stream.set_nodelay(true);
    let mut reader = match stream.try_clone() {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("client {id}: clone failed: {error}");
            return;
        }
    };

    let attached = Arc::new(AtomicBool::new(false));
    let (tx, events) = mpsc::channel::<UiEvent>();

    thread::Builder::new()
        .name(format!("auuki-writer-{id}"))
        .spawn(move || writer_loop(stream, events))
        .expect("spawn client writer");

    thread::Builder::new()
        .name(format!("auuki-reader-{id}"))
        .spawn(move || {
            let connected = inbox.send(CoreMsg::Connected { id, tx, attached });
            if connected.is_err() {
                return;
            }

            loop {
                match read_frame::<Command>(&mut reader) {
                    Ok(command) => {
                        if inbox.send(CoreMsg::Client { id, command }).is_err() {
                            break;
                        }
                    }
                    Err(RpcError::Disconnected) => break,
                    Err(error) => {
                        eprintln!("client {id}: {error}");
                        break;
                    }
                }
            }

            let _ = inbox.send(CoreMsg::Disconnected { id });
        })
        .expect("spawn client reader");
}

fn writer_loop(mut stream: TcpStream, events: Receiver<UiEvent>) {
    while let Ok(event) = events.recv() {
        if write_frame(&mut stream, &event).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}
