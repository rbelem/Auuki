//! The loopback handshake: a connection proves it is the app's own UI before the service
//! will answer it, and the token file is readable only by the app's UID.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use auuki_protocol::{Command, RpcError, ServiceEventBody, UiEvent};
use auuki_service::auth::AuthToken;
use auuki_service::rpc::{read_frame, write_frame};
use auuki_service::net::spawn_acceptor;
use auuki_service::service::{run_core, CoreMsg};

/// A real listener and core, so the test exercises the acceptor's handshake, not a copy.
struct Server {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    inbox: mpsc::SyncSender<CoreMsg>,
    acceptor: JoinHandle<()>,
    core: JoinHandle<()>,
}

impl Server {
    fn start(token: AuthToken) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (inbox, core_inbox) = mpsc::sync_channel(100);
        let stop = Arc::new(AtomicBool::new(false));
        let acceptor = spawn_acceptor(listener, inbox.clone(), stop.clone(), token);
        let core = thread::spawn(move || run_core(core_inbox, None));
        Self {
            addr,
            stop,
            inbox,
            acceptor,
            core,
        }
    }

    fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.inbox.send(CoreMsg::Shutdown);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        let _ = self.acceptor.join();
        let _ = self.core.join();
    }
}

#[test]
fn a_connection_without_the_token_is_closed_before_any_event() {
    let server = Server::start(AuthToken::generate());
    let mut stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    write_frame(&mut stream, &Command::Attach).expect("write Attach");

    assert_eq!(
        read_frame::<UiEvent>(&mut stream),
        Err(RpcError::Disconnected),
        "an unauthenticated first frame must not reach the core"
    );
    server.stop();
}

#[test]
fn a_wrong_token_is_rejected() {
    let server = Server::start(AuthToken::generate());
    let mut stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    write_frame(
        &mut stream,
        &Command::Auth {
            token: "not-the-token".to_owned(),
        },
    )
    .expect("write Auth");

    assert_eq!(
        read_frame::<UiEvent>(&mut stream),
        Err(RpcError::Disconnected)
    );
    server.stop();
}

#[test]
fn the_right_token_gets_the_attach_snapshot() {
    let token = AuthToken::generate();
    let server = Server::start(token.clone());
    let mut stream = TcpStream::connect(server.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");

    write_frame(
        &mut stream,
        &Command::Auth {
            token: token.as_str().to_owned(),
        },
    )
    .expect("write Auth");
    write_frame(&mut stream, &Command::Attach).expect("write Attach");

    match read_frame::<UiEvent>(&mut stream).expect("authenticated attach answers") {
        UiEvent::ServiceEvent(event) => {
            assert!(
                matches!(event.body, ServiceEventBody::Snapshot(_)),
                "Attach answers with a snapshot"
            );
        }
        other => panic!("expected a service event, got {other:?}"),
    }
    server.stop();
}

#[cfg(unix)]
#[test]
fn the_token_file_is_owner_only_and_round_trips() {
    use std::os::unix::fs::PermissionsExt;

    let dir = unique_dir("auth-file");
    let path = dir.join("token");
    let token = AuthToken::generate();
    token.write_to(&path).expect("write token");

    let mode = std::fs::metadata(&path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "only the app's UID may read the token");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read").trim(),
        token.as_str()
    );
    assert!(token.matches(token.as_str()));
    assert!(!token.matches("not-the-token"));

    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn a_symlinked_token_path_is_refused() {
    use std::os::unix::fs::symlink;

    let dir = unique_dir("auth-link");
    let target = dir.join("target");
    std::fs::write(&target, "attacker").expect("target");
    let link = dir.join("token");
    symlink(&target, &link).expect("symlink");

    let error = AuthToken::generate()
        .write_to(&link)
        .expect_err("a symlink must not be followed");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        std::fs::read_to_string(&target).expect("target survives"),
        "attacker"
    );

    let _ = std::fs::remove_dir_all(dir);
}

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("auuki-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}
