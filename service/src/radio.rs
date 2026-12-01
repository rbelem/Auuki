//! The trainer thread: one blocking adapter, one request channel, one power stream.
//!
//! The session core never sees a Bluetooth stack. It sends a [`RadioRequest`] and
//! receives [`CoreMsg`] values, exactly as it receives ticks from the timer, so the
//! core stays pure and this thread owns every blocking call.
//!
//! Reconnect is bounded and it cannot run after a rider disconnect. The reconnect
//! loop lives inside [`ride`], and an intentional disconnect is one of the two ways
//! out of it, so the state position carries the rule: no code below the loop can
//! reach a second connect once the rider has left. [`Disconnect`] carries the reason
//! across the adapter boundary, because a dropout must not be written to while an
//! intentional disconnect resets the trainer first (6ee9082).
//!
//! Role links are the other shape and live in [`sensor`]: one worker per sensor, no
//! reconnect, and no control writes. [`Radios`] is the core's handle on both.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::thread;
use std::time::Duration;

use auuki_ble::{PowerSample, SourceError, TrainerTarget};
use auuki_protocol::DeviceRole;

use crate::rpc::DeviceInfo;
use crate::service::CoreMsg;

/// Why a link is being dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disconnect {
    /// The link failed. Write nothing to it.
    Dropout,
    /// The rider asked. Reset the trainer, then drop the link.
    Intentional,
}

/// The service side of one Bluetooth adapter. The real implementation wraps
/// `auuki_ble::radio::TrainerRadio`; a test implements it over a script.
pub trait Radio: Send {
    /// Devices the adapter sees within `timeout`.
    fn scan(&mut self, timeout: Duration) -> Result<Vec<DeviceInfo>, SourceError>;
    /// Every role the adapter sees, for the device chooser. Scripted radios model
    /// only a trainer, so the default is the narrow scan.
    fn scan_all(&mut self, timeout: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        self.scan(timeout)
    }
    /// Connect to `id`, discover services and start notifying. Returns the
    /// advertised name, which is what the UI shows.
    fn connect(&mut self, id: &str) -> Result<String, SourceError>;
    /// The next 1 Hz sample, waiting at most `wait`. `Ok(None)` is a quiet but live
    /// link, not a dropout.
    fn poll_sample(&mut self, wait: Duration) -> Result<Option<PowerSample>, SourceError>;
    /// Write one target to the control point. The core maps the wire target, so
    /// this seam never sees a protocol type.
    fn set_target(&mut self, target: TrainerTarget) -> Result<(), SourceError>;
    /// Drop the link, and reset the trainer when the rider asked for it.
    fn close(&mut self, reason: Disconnect);
}

/// What the core asks the trainer thread to do.
#[derive(Clone, Debug, PartialEq)]
pub enum RadioRequest {
    /// List what the adapter sees. Answered with `CoreMsg::Devices`.
    Scan,
    /// Connect to the first device the adapter lists.
    ConnectFirst,
    /// Connect to one device id from a `Devices` event.
    Connect(String),
    /// Reset, close, and do not reconnect.
    Disconnect,
    /// Connect to one listed id as a specific role. Answered with
    /// `CoreMsg::SensorConnected`.
    ConnectRole { id: String, role: DeviceRole },
    /// Drop one role link by id, leaving the other links alone.
    DisconnectId(String),
    /// Write a target to the connected trainer's control point. Sent again on
    /// every link-up, because a reconnect resets the control point.
    SetTarget(TrainerTarget),
}

/// The service's handles on the threads that own Bluetooth.
///
/// A trainer link has its own lifecycle (control writes, bounded reconnects) and a
/// role link is an independent read-only stream, so each kind has its own thread and
/// channel. A build or a test can hold one without the other.
#[derive(Debug)]
pub struct Radios {
    pub trainer: Option<Sender<RadioRequest>>,
    pub sensors: Option<Sender<RadioRequest>>,
}

/// The wire role as the transport role. Used to ask the BLE crate whether a
/// role has a codec before the service publishes a slot for it.
pub fn role_to_ble(role: DeviceRole) -> auuki_ble::DeviceRole {
    match role {
        DeviceRole::Controllable => auuki_ble::DeviceRole::Controllable,
        DeviceRole::SpeedCadence => auuki_ble::DeviceRole::SpeedCadence,
        DeviceRole::PowerMeter => auuki_ble::DeviceRole::PowerMeter,
        DeviceRole::HeartRate => auuki_ble::DeviceRole::HeartRate,
        DeviceRole::SmO2 => auuki_ble::DeviceRole::SmO2,
        DeviceRole::CoreTemp => auuki_ble::DeviceRole::CoreTemp,
        DeviceRole::OpenBikeControl => auuki_ble::DeviceRole::OpenBikeControl,
        DeviceRole::RaceController => auuki_ble::DeviceRole::RaceController,
        DeviceRole::Generic => auuki_ble::DeviceRole::Generic,
    }
}

/// The transport role and the wire role name the same thing. An explicit match
/// keeps a new role a compile error here instead of a silently wrong number on
/// the wire.
pub fn role_from_ble(role: auuki_ble::DeviceRole) -> DeviceRole {
    match role {
        auuki_ble::DeviceRole::Controllable => DeviceRole::Controllable,
        auuki_ble::DeviceRole::SpeedCadence => DeviceRole::SpeedCadence,
        auuki_ble::DeviceRole::PowerMeter => DeviceRole::PowerMeter,
        auuki_ble::DeviceRole::HeartRate => DeviceRole::HeartRate,
        auuki_ble::DeviceRole::SmO2 => DeviceRole::SmO2,
        auuki_ble::DeviceRole::CoreTemp => DeviceRole::CoreTemp,
        auuki_ble::DeviceRole::OpenBikeControl => DeviceRole::OpenBikeControl,
        auuki_ble::DeviceRole::RaceController => DeviceRole::RaceController,
        auuki_ble::DeviceRole::Generic => DeviceRole::Generic,
    }
}

/// Timing for the trainer thread. Injected so a test never sleeps.
#[derive(Clone, Debug)]
pub struct RadioConfig {
    pub scan_timeout: Duration,
    /// How long one poll waits before the thread checks for commands again.
    pub poll_wait: Duration,
    /// Waits between reconnect attempts after the first failure. Its length is the
    /// number of retries, so the total wait is bounded.
    pub backoff: Vec<Duration>,
}

impl Default for RadioConfig {
    fn default() -> Self {
        Self {
            scan_timeout: Duration::from_secs(10),
            poll_wait: Duration::from_millis(250),
            backoff: vec![
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
                Duration::from_secs(15),
            ],
        }
    }
}

/// Start the trainer thread. The returned handle is the core's only way to reach
/// it; dropping it stops the thread after its current poll.
pub fn spawn_radio(
    mut radio: impl Radio + 'static,
    inbox: SyncSender<CoreMsg>,
    config: RadioConfig,
) -> Sender<RadioRequest> {
    let (commands, requests) = mpsc::channel();
    thread::Builder::new()
        .name("auuki-radio".to_string())
        .spawn(move || serve(&mut radio, &inbox, &requests, &config))
        .expect("spawn radio thread");
    commands
}

/// Spawn the platform radios, or `None` when this build has no transport.
#[cfg(feature = "radio")]
pub fn spawn_available_radio(inbox: SyncSender<CoreMsg>) -> Option<Radios> {
    let trainer = spawn_radio(
        crate::radio::btleplug::BtleplugRadio::default(),
        inbox.clone(),
        RadioConfig::default(),
    );
    let sensors = spawn_sensor_radio(
        Box::new(crate::radio::btleplug::platform_sensor),
        inbox,
        RadioConfig::default(),
    );
    Some(Radios {
        trainer: Some(trainer),
        sensors: Some(sensors),
    })
}

/// Spawn the platform radios, or `None` when this build has no transport.
#[cfg(not(feature = "radio"))]
pub fn spawn_available_radio(_inbox: SyncSender<CoreMsg>) -> Option<Radios> {
    None
}

#[cfg(feature = "radio")]
mod btleplug;

pub mod sensor;
pub use sensor::{spawn_sensor_radio, SensorFactory, SensorLink};

/// Why `serve` returned early.
enum Flow {
    /// The core is gone: stop the thread.
    Stop,
    /// The thread is idle and waits for the next request.
    Idle,
}

/// Why a reconnect attempt loop ended.
enum Link {
    Up,
    /// The rider disconnected while waiting; the core already knows.
    GiveUp,
    /// The core is gone.
    Stop,
}

/// Why the pump loop ended.
enum Pump {
    /// The link failed. Reconnect.
    Dropped,
    Ended(Flow),
}

fn serve(
    radio: &mut dyn Radio,
    inbox: &SyncSender<CoreMsg>,
    requests: &Receiver<RadioRequest>,
    config: &RadioConfig,
) {
    loop {
        let request = match requests.recv() {
            Ok(request) => request,
            // The core dropped its handle: the service is shutting down.
            Err(_) => return,
        };
        let flow = match request {
            RadioRequest::Scan => {
                let devices = match radio.scan_all(config.scan_timeout) {
                    Ok(devices) => devices,
                    Err(error) => {
                        eprintln!("radio: scan failed: {error}");
                        Vec::new()
                    }
                };
                if inbox.send(CoreMsg::Devices(devices)).is_err() {
                    Flow::Stop
                } else {
                    Flow::Idle
                }
            }
            RadioRequest::ConnectFirst => match radio.scan(config.scan_timeout) {
                Ok(devices) => match devices.into_iter().next() {
                    Some(device) => ride(radio, &device.id, inbox, requests, config),
                    None => report_failure(inbox),
                },
                Err(error) => {
                    eprintln!("radio: scan failed: {error}");
                    report_failure(inbox)
                }
            },
            RadioRequest::Connect(id) => ride(radio, &id, inbox, requests, config),
            // Idle already: the core published the disconnection itself.
            RadioRequest::Disconnect => Flow::Idle,
            // A target that arrives while no link is up stays in ControlState and
            // is written on the next `DeviceConnected`.
            RadioRequest::SetTarget(_) => Flow::Idle,
            // Role links belong to the sensor thread; the core routes them there.
            RadioRequest::ConnectRole { .. } | RadioRequest::DisconnectId(_) => Flow::Idle,
        };
        if let Flow::Stop = flow {
            return;
        }
    }
}

/// Connect, pump until the link ends, and reconnect on a dropout.
///
/// Every path out of this function is either a rider disconnect or an exhausted
/// backoff; both leave `serve` idle, so a later link error cannot start a connect
/// the rider did not ask for.
fn ride(
    radio: &mut dyn Radio,
    id: &str,
    inbox: &SyncSender<CoreMsg>,
    requests: &Receiver<RadioRequest>,
    config: &RadioConfig,
) -> Flow {
    loop {
        match connect(radio, id, inbox, requests, config) {
            Link::Up => {}
            Link::Stop => return Flow::Stop,
            Link::GiveUp => return report_failure(inbox),
        }
        match pump(radio, inbox, requests, config) {
            Pump::Dropped => {
                eprintln!("radio: link lost, reconnecting to {id}");
                // The link machine moves Connected -> Connecting for the visible
                // retry; the core decides nothing about the reconnect itself.
                let _ = inbox.send(CoreMsg::DeviceLinkLost);
                radio.close(Disconnect::Dropout);
            }
            Pump::Ended(flow) => return flow,
        }
    }
}

/// Connect, retrying with the configured bounded backoff.
fn connect(
    radio: &mut dyn Radio,
    id: &str,
    inbox: &SyncSender<CoreMsg>,
    requests: &Receiver<RadioRequest>,
    config: &RadioConfig,
) -> Link {
    let mut attempt = 0usize;
    loop {
        attempt += 1;
        match radio.connect(id) {
            Ok(name) => {
                if inbox.send(CoreMsg::DeviceConnected { name }).is_err() {
                    radio.close(Disconnect::Intentional);
                    return Link::Stop;
                }
                return Link::Up;
            }
            Err(error) => eprintln!("radio: connect to {id} (attempt {attempt}): {error}"),
        }
        let Some(wait) = config.backoff.get(attempt - 1).copied() else {
            return Link::GiveUp;
        };
        match wait_between_attempts(wait, requests) {
            Wait::Elapsed => {}
            Wait::Disconnect => return Link::GiveUp,
            Wait::Closed => return Link::Stop,
        }
    }
}

/// Pump samples until the link fails or the rider disconnects.
fn pump(
    radio: &mut dyn Radio,
    inbox: &SyncSender<CoreMsg>,
    requests: &Receiver<RadioRequest>,
    config: &RadioConfig,
) -> Pump {
    loop {
        match requests.try_recv() {
            Ok(RadioRequest::Disconnect) => {
                radio.close(Disconnect::Intentional);
                let _ = inbox.send(CoreMsg::DeviceDisconnected);
                return Pump::Ended(Flow::Idle);
            }
            Err(TryRecvError::Disconnected) => {
                radio.close(Disconnect::Intentional);
                return Pump::Ended(Flow::Stop);
            }
            // A target write is the whole point of the pump: it must not wait for
            // the next 1 Hz sample.
            Ok(RadioRequest::SetTarget(target)) => {
                if let Err(error) = radio.set_target(target) {
                    let _ = inbox.send(CoreMsg::TargetRefused(error.to_string()));
                }
            }
            // A scan or a connect request while riding is dropped: the chooser is
            // not on screen during a ride.
            Ok(_) | Err(TryRecvError::Empty) => {}
        }

        match radio.poll_sample(config.poll_wait) {
            Ok(Some(sample)) => {
                // The trainer channel emits PowerSample only. Watts drive auto-pause,
                // auto-resume and auto-start in the reducer.
                if inbox
                    .send(CoreMsg::PowerSample(i32::from(sample.watts)))
                    .is_err()
                {
                    radio.close(Disconnect::Intentional);
                    return Pump::Ended(Flow::Stop);
                }
            }
            Ok(None) => {}
            Err(error) => {
                // A rider disconnect that arrived while the poll was blocked wins
                // over the dropout the poll reported.
                if let Ok(RadioRequest::Disconnect) = requests.try_recv() {
                    radio.close(Disconnect::Intentional);
                    let _ = inbox.send(CoreMsg::DeviceDisconnected);
                    return Pump::Ended(Flow::Idle);
                }
                eprintln!("radio: {error}");
                return Pump::Dropped;
            }
        }
    }
}

/// Tell the core the link is not up, and stay idle.
fn report_failure(inbox: &SyncSender<CoreMsg>) -> Flow {
    if inbox.send(CoreMsg::DeviceDisconnected).is_err() {
        Flow::Stop
    } else {
        Flow::Idle
    }
}

enum Wait {
    Elapsed,
    Disconnect,
    Closed,
}

fn wait_between_attempts(wait: Duration, requests: &Receiver<RadioRequest>) -> Wait {
    if wait.is_zero() {
        return Wait::Elapsed;
    }
    match requests.recv_timeout(wait) {
        Err(RecvTimeoutError::Timeout) => Wait::Elapsed,
        Err(RecvTimeoutError::Disconnected) => Wait::Closed,
        Ok(RadioRequest::Disconnect) => Wait::Disconnect,
        Ok(_) => Wait::Elapsed,
    }
}
