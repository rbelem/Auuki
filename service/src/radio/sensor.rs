//! The role links: several read-only sensors at once, one worker thread per link.
//!
//! A trainer has its own lifecycle (control writes, bounded reconnects) and lives in
//! the parent module. A heart-rate strap, a power meter or a speed sensor is a
//! read-only stream with no reconnect: when it drops, the core says so and the rider
//! chooses. The two shapes do not share a thread.
//!
//! `auuki_ble::SensorRadio` holds N links and its `poll_events` returns a flat list
//! without the link each event came from. One worker per link keeps the attribution
//! exact: every batch a worker polls belongs to the one role it connected. A
//! dispatcher owns the channel the core talks to and spawns or closes workers by id.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::thread;
use std::time::Duration;

use auuki_ble::{LinkEvent, SourceError};
use auuki_protocol::DeviceRole;

use super::{RadioConfig, RadioRequest};
use crate::service::CoreMsg;

/// The service side of one role link. `auuki_ble::SensorRadio` is the real
/// implementation; a test implements it over a script.
pub trait SensorLink: Send {
    /// Connect to `id` for `role`. Returns the advertised name.
    fn connect(
        &mut self,
        id: &str,
        role: DeviceRole,
        timeout: Duration,
    ) -> Result<String, SourceError>;
    /// One event per link that notified within `wait`. Readings and controller
    /// reports share the same stream because a role link carries exactly one.
    fn poll_events(&mut self, wait: Duration) -> Result<Vec<LinkEvent>, SourceError>;
    /// Drop the link with `id`.
    fn close(&mut self, id: &str);
}

/// Builds a fresh link radio. The platform build hands out a
/// `auuki_ble::SensorRadio`; a test hands out scripted links.
pub type SensorFactory = Box<dyn Fn() -> Result<Box<dyn SensorLink>, SourceError> + Send>;

/// What the dispatcher tells a worker.
enum LinkRequest {
    /// The link is still wanted. A duplicate connect is a no-op, not a second link.
    Alive,
    /// The core dropped this link.
    Close,
}

/// Start the dispatcher that owns every role link. The returned handle is the core's
/// only way to reach it; dropping it closes every link.
pub fn spawn_sensor_radio(
    factory: SensorFactory,
    inbox: SyncSender<CoreMsg>,
    config: RadioConfig,
) -> Sender<RadioRequest> {
    let (commands, requests) = mpsc::channel();
    thread::Builder::new()
        .name("auuki-sensors".to_string())
        .spawn(move || dispatch(&factory, &inbox, &requests, &config))
        .expect("spawn sensor thread");
    commands
}

fn dispatch(
    factory: &SensorFactory,
    inbox: &SyncSender<CoreMsg>,
    requests: &Receiver<RadioRequest>,
    config: &RadioConfig,
) {
    let mut links: HashMap<String, Sender<LinkRequest>> = HashMap::new();
    loop {
        let request = match requests.recv() {
            Ok(request) => request,
            // The core dropped its handle: the service is shutting down.
            Err(_) => {
                for commands in links.values() {
                    let _ = commands.send(LinkRequest::Close);
                }
                return;
            }
        };
        match request {
            RadioRequest::ConnectRole { id, role } => {
                if let Some(commands) = links.get(&id) {
                    if commands.send(LinkRequest::Alive).is_ok() {
                        continue;
                    }
                    // The worker ended on its own; the slot is free again.
                    links.remove(&id);
                }
                match factory() {
                    Ok(radio) => {
                        let (commands, control) = mpsc::channel();
                        links.insert(id.clone(), commands);
                        let worker = Worker {
                            id: id.clone(),
                            role,
                            radio,
                            inbox: inbox.clone(),
                            config: config.clone(),
                        };
                        if let Err(error) = thread::Builder::new()
                            .name("auuki-role".to_string())
                            .spawn(move || worker.run(control))
                        {
                            eprintln!("sensor: spawn failed: {error}");
                            links.remove(&id);
                            let _ = inbox.send(CoreMsg::SensorDisconnected { id });
                        }
                    }
                    Err(error) => {
                        eprintln!("sensor: no radio: {error}");
                        let _ = inbox.send(CoreMsg::SensorDisconnected { id });
                    }
                }
            }
            RadioRequest::DisconnectId(id) => {
                // A send failure means the worker already closed the link.
                if let Some(commands) = links.remove(&id) {
                    let _ = commands.send(LinkRequest::Close);
                }
            }
            // Scan and trainer commands belong to the trainer thread. Receiving one
            // here is a routing bug, not something to act on.
            RadioRequest::Scan
            | RadioRequest::ConnectFirst
            | RadioRequest::Connect(_)
            | RadioRequest::Disconnect
            | RadioRequest::SetTarget(_) => {}
        }
    }
}

/// One connected role link, pumping until the core closes it or the stream ends.
struct Worker {
    id: String,
    role: DeviceRole,
    radio: Box<dyn SensorLink>,
    inbox: SyncSender<CoreMsg>,
    config: RadioConfig,
}

impl Worker {
    fn run(mut self, control: Receiver<LinkRequest>) {
        let name = match self
            .radio
            .connect(&self.id, self.role, self.config.scan_timeout)
        {
            Ok(name) => name,
            Err(error) => {
                eprintln!("sensor {}: connect failed: {error}", self.id);
                self.report_down();
                return;
            }
        };
        if self
            .inbox
            .send(CoreMsg::SensorConnected {
                id: self.id.clone(),
                name,
            })
            .is_err()
        {
            self.radio.close(&self.id);
            return;
        }

        loop {
            match control.try_recv() {
                Ok(LinkRequest::Alive) | Err(TryRecvError::Empty) => {}
                Ok(LinkRequest::Close) | Err(TryRecvError::Disconnected) => {
                    self.radio.close(&self.id);
                    self.report_down();
                    return;
                }
            }

            match self.radio.poll_events(self.config.poll_wait) {
                Ok(events) => {
                    for event in events {
                        let message = match event {
                            LinkEvent::Reading(reading) => CoreMsg::SensorSample(reading),
                            LinkEvent::Control(control) => CoreMsg::SensorControl(control),
                        };
                        if self.inbox.send(message).is_err() {
                            self.radio.close(&self.id);
                            return;
                        }
                    }
                }
                Err(error) => {
                    eprintln!("sensor {}: {error}", self.id);
                    self.radio.close(&self.id);
                    self.report_down();
                    return;
                }
            }
        }
    }

    /// Tell the core this link is down. Its slot and its last reading go with it.
    fn report_down(&self) {
        let _ = self.inbox.send(CoreMsg::SensorDisconnected {
            id: self.id.clone(),
        });
    }
}
