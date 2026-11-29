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

use crate::rpc::{read_frame, write_frame, Command, RpcError, ServiceEvent};
use crate::session::{transition, Effect, Event, Session};

/// Everything that can reach the core, from any thread.
pub enum CoreMsg {
    /// A client socket opened. It starts detached, like the model's Absent UI.
    Connected {
        id: u64,
        tx: Sender<ServiceEvent>,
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
}

struct Subscriber {
    tx: Sender<ServiceEvent>,
    attached: Arc<AtomicBool>,
}

struct Core {
    session: Session,
    version: u64,
    tick: u64,
    subscribers: HashMap<u64, Subscriber>,
    state_path: Option<PathBuf>,
}

impl Core {
    fn new(state_path: Option<PathBuf>) -> Self {
        Self {
            session: Session::new(),
            version: 0,
            tick: 0,
            subscribers: HashMap::new(),
            state_path,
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
            CoreMsg::Tick { tick } => {
                self.tick = tick;
                eprintln!(
                    "tick={} version={} watch={:?} workout={:?} interval={} subscribers={}",
                    tick,
                    self.version,
                    self.session.watch_status,
                    self.session.workout_status,
                    self.session.interval_index,
                    self.attached_count()
                );
                self.broadcast(ServiceEvent::Heartbeat {
                    version: self.version,
                    tick,
                });
            }
        }
    }

    fn handle_command(&mut self, id: u64, command: Command) {
        match command {
            Command::Attach => {
                self.set_attached(id, true);
                self.send_snapshot(id);
            }
            Command::Resync => {
                self.set_attached(id, true);
                self.send_snapshot(id);
            }
            Command::Detach => {
                self.set_attached(id, false);
            }
            Command::SendCommand { event } => {
                if self.is_attached(id) {
                    self.apply(event);
                } else {
                    self.send_to(
                        id,
                        ServiceEvent::Error {
                            error: RpcError::NotAttached,
                        },
                    );
                }
            }
        }
    }

    /// The only place the authoritative session changes.
    fn apply(&mut self, event: Event) {
        let (next, effects) = transition(self.session.clone(), event);
        if next == self.session {
            return;
        }

        self.session = next;
        self.version += 1;
        self.run_effects(effects);
        self.broadcast(ServiceEvent::SessionChanged {
            version: self.version,
            session: self.session.clone(),
        });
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

    fn send_snapshot(&mut self, id: u64) {
        let event = ServiceEvent::Snapshot {
            version: self.version,
            session: self.session.clone(),
        };
        self.send_to(id, event);
    }

    fn send_to(&mut self, id: u64, event: ServiceEvent) {
        let dead = match self.subscribers.get(&id) {
            Some(sub) => sub.tx.send(event).is_err(),
            None => false,
        };
        if dead {
            self.subscribers.remove(&id);
        }
    }

    fn broadcast(&mut self, event: ServiceEvent) {
        let dead: Vec<u64> = self
            .subscribers
            .iter()
            .filter(|(_, sub)| sub.attached.load(Ordering::Relaxed))
            .filter_map(|(id, sub)| sub.tx.send(event.clone()).err().map(|_| *id))
            .collect();
        for id in dead {
            self.subscribers.remove(&id);
        }
    }
}

/// Run the core loop on the calling thread. Returns only if every sender is
/// gone, which means every thread feeding it has stopped.
pub fn run_core(inbox: Receiver<CoreMsg>, state_path: Option<PathBuf>) {
    let mut core = Core::new(state_path);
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
    let (tx, events) = mpsc::channel::<ServiceEvent>();
    let error_tx = tx.clone();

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
                        let _ = error_tx.send(ServiceEvent::Error { error });
                        break;
                    }
                }
            }

            let _ = inbox.send(CoreMsg::Disconnected { id });
        })
        .expect("spawn client reader");
}

fn writer_loop(mut stream: TcpStream, events: Receiver<ServiceEvent>) {
    while let Ok(event) = events.recv() {
        if write_frame(&mut stream, &event).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}
