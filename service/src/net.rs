//! Socket accept/read/write plumbing for the service.

use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use crate::auth::AuthToken;
use crate::rpc::{read_frame, write_frame, Command, RpcError, UiEvent};
use crate::service::CoreMsg;

pub fn spawn_acceptor(
    listener: TcpListener,
    inbox: SyncSender<CoreMsg>,
    stop: Arc<AtomicBool>,
    token: AuthToken,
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
                        spawn_client(next_id, stream, inbox.clone(), token.clone());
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

fn spawn_client(id: u64, stream: TcpStream, inbox: SyncSender<CoreMsg>, token: AuthToken) {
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
            // The first frame is the handshake. Until it matches, this connection never
            // reaches the core and is never counted as a subscriber.
            match read_frame::<Command>(&mut reader) {
                Ok(Command::Auth { token: presented }) if token.matches(&presented) => {}
                Ok(_) => {
                    eprintln!("client {id}: {}", RpcError::Unauthorized);
                    return;
                }
                Err(RpcError::Disconnected) => return,
                Err(error) => {
                    eprintln!("client {id}: {error}");
                    return;
                }
            }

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

