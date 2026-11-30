//! The persistent session service as Android runs it.
//!
//! Same core as the desktop binary: one thread owns the session, a timer ticks it, and a
//! loopback listener serves the UI with length-prefixed JSON. Android only changes who starts
//! and stops it: `dev.rune.AuukiService` holds a foreground notification and calls the JNI
//! entry points in `jni`, which call [`start`] and [`stop`].
//!
//! The service and the UI share the app process, so loopback is the whole bridge. That keeps
//! one transport for desktop and Android. Loopback is reachable by every app on the device,
//! so the listener requires the per-process token from [`auuki_service::auth`]: the host sets
//! `AUUKI_TOKEN_PATH` to this app's private files directory, and the UI reads the same file.
//! The host also sets `AUUKI_STATE_PATH` there, so a killed process resumes its session
//! paused instead of losing the ride, and `AUUKI_CREDENTIALS_DIR` there, so cloud-sync
//! tokens live in the app's private storage.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auuki_service::auth::{AuthToken, token_path};
use auuki_service::net::spawn_acceptor;
use auuki_service::radio::spawn_available_radio;
use auuki_service::service::{CoreMsg, Paths, run_core_with};
use auuki_service::timer::spawn_timer;

/// Where the UI looks. Keep in sync with `auuki_ui::transport::SERVICE_ADDR`.
pub const DEFAULT_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 41873);

/// How long `stop` waits for the accept loop to see its flag.
const STOP_JOIN_TIMEOUT: Duration = Duration::from_millis(200);

/// One running service. Dropping it closes the core inbox.
struct Running {
    inbox: SyncSender<CoreMsg>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    acceptor: JoinHandle<()>,
    core: JoinHandle<()>,
    token_file: PathBuf,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// True while the core reports an open ride. The Kotlin host polls this to hold the
/// activity's FLAG_KEEP_SCREEN_ON, and the core's observer updates it on every open, pause
/// and stop.
static SCREEN_AWAKE: AtomicBool = AtomicBool::new(false);

/// Whether the core currently has a ride open. False before the core reports, so a device
/// with no ride never keeps the screen on.
pub fn recording_active() -> bool {
    SCREEN_AWAKE.load(Ordering::SeqCst)
}

/// Start the service on `addr`, or return the address of the one already running.
///
/// Idempotent: the Android foreground service and the app both call this on startup, and a
/// second call must not bind a second listener or start a second session.
pub fn start(addr: SocketAddr) -> Result<SocketAddr, String> {
    start_with(addr, paths_from_env())
}

/// The destinations the Android host exports before the library starts.
fn paths_from_env() -> Paths {
    let fit = std::env::var_os("AUUKI_FIT_PATH").map(PathBuf::from);
    let activities = fit
        .as_ref()
        .and_then(|path| path.parent())
        .map(PathBuf::from);
    Paths {
        state: std::env::var_os("AUUKI_STATE_PATH").map(PathBuf::from),
        fit,
        activities,
        credentials: std::env::var_os("AUUKI_CREDENTIALS_DIR").map(PathBuf::from),
        workouts: std::env::var_os("AUUKI_WORKOUTS_DIR").map(PathBuf::from),
    }
}

/// Start the service with the destinations supplied directly instead of read from the
/// environment. A test picks its own temp files; the device gets the host's private
/// directory through `start`. Idempotent like `start`, and a second call keeps the paths
/// the first one was given.
pub fn start_with(addr: SocketAddr, paths: Paths) -> Result<SocketAddr, String> {
    let mut slot = RUNNING
        .lock()
        .map_err(|_| "service lock is poisoned".to_owned())?;
    if let Some(running) = slot.as_ref() {
        return Ok(running.addr);
    }

    let listener = TcpListener::bind(addr).map_err(|error| format!("bind {addr}: {error}"))?;
    let bound = listener
        .local_addr()
        .map_err(|error| format!("local_addr: {error}"))?;

    // The token is written before the acceptor starts, so a client that wins the race to
    // connect still cannot be processed until it has read the file.
    let token = AuthToken::generate();
    let token_file = token_path(bound.port());
    token
        .write_to(&token_file)
        .map_err(|error| format!("write token {}: {error}", token_file.display()))?;

    let (inbox, core_inbox) = mpsc::sync_channel(100);
    // The host holds the screen awake through this observer. Installing it before the
    // acceptor can accept a client means the first ride transition cannot be missed.
    let _ = inbox.send(CoreMsg::ObserveRecording(Arc::new(|active| {
        SCREEN_AWAKE.store(active, Ordering::SeqCst);
    })));
    let stop = Arc::new(AtomicBool::new(false));

    let _timer = spawn_timer(inbox.clone());
    let acceptor = spawn_acceptor(listener, inbox.clone(), stop.clone(), token);
    // The radio feature is enabled for this crate, so a real BLE link starts with the service
    // and dies with it. On a build without it, this is None and device commands report that.
    let radio = spawn_available_radio(inbox.clone());
    let updates = inbox.clone();
    let core = thread::Builder::new()
        .name("auuki-core".to_owned())
        .spawn(move || run_core_with(core_inbox, paths, radio, Some(updates)))
        .map_err(|error| format!("spawn core: {error}"))?;

    *slot = Some(Running {
        inbox,
        stop,
        addr: bound,
        acceptor,
        core,
        token_file,
    });
    Ok(bound)
}

/// Stop the service and release its port. Idempotent; a no-op when nothing runs.
pub fn stop() {
    let running = RUNNING.lock().ok().and_then(|mut slot| slot.take());
    let Some(running) = running else {
        return;
    };

    running.stop.store(true, Ordering::SeqCst);
    // The core drops every subscriber and returns; the timer then fails its next send.
    let _ = running.inbox.send(CoreMsg::Shutdown);
    // Wake the accept loop so it sees the flag and closes the listener.
    let _ = TcpStream::connect_timeout(&running.addr, STOP_JOIN_TIMEOUT);
    let _ = running.acceptor.join();
    let _ = running.core.join();
    // A token for a service that no longer runs authenticates nothing; removing it keeps a
    // stale secret off the filesystem.
    let _ = std::fs::remove_file(&running.token_file);
    SCREEN_AWAKE.store(false, Ordering::SeqCst);
}

/// True while a service is running in this process.
pub fn is_running() -> bool {
    RUNNING.lock().map(|slot| slot.is_some()).unwrap_or(false)
}
