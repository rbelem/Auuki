//! Loopback listener for the Strava authorization redirect.
//!
//! Strava sends the rider back to the registered redirect URI with a `code` and the `state`
//! the service generated. A native app has no page to hand that to, so the service binds a
//! loopback HTTP endpoint and lets the browser's redirect land there. The callback only
//! parses the request and forwards it to the sync worker; the shell owns the state check and
//! the token exchange.
//!
//! The listener stops with its [CallbackHandle]. Android's service can stop and start again,
//! so a second run must be able to bind the same port.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::sync::runtime::Request;

/// The path registered with Strava. Paired with the loopback address it forms the redirect
/// URI: `http://127.0.0.1:<port>/oauth/strava`.
pub const CALLBACK_PATH: &str = "/oauth/strava";

/// A browser sends a short GET. Anything larger is not our redirect.
const MAX_REQUEST_BYTES: usize = 8 * 1024;

/// How often the accept loop checks its stop flag. Short enough that a stopped service
/// releases the port promptly.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// The redirect as the callback understood it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Redirect {
    Code {
        code: String,
        state: String,
    },
    Error {
        message: String,
    },
    /// Not the redirect path, or not a GET: acknowledge nothing.
    Ignored,
}

/// Why a redirect could not be used. The response still names the missing piece; the shell
/// never sees a half-redirect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedirectError {
    MissingParameter(&'static str),
    MalformedQuery,
}

/// Parse the request target of the first request line.
pub fn parse_request_line(line: &str) -> Result<Redirect, RedirectError> {
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    if method != "GET" {
        return Ok(Redirect::Ignored);
    }
    let Some((path, query)) = target.split_once('?') else {
        return Ok(Redirect::Ignored);
    };
    if path != CALLBACK_PATH {
        return Ok(Redirect::Ignored);
    }

    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = None;
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            return Err(RedirectError::MalformedQuery);
        };
        let value = decode(value);
        match name {
            "code" => code = Some(value),
            "state" => state = Some(value),
            "error" => error = Some(value),
            "error_description" => description = Some(value),
            _ => {}
        }
    }

    if let Some(error) = error {
        return Ok(Redirect::Error {
            message: bound(description.unwrap_or(error)),
        });
    }
    let code = code.ok_or(RedirectError::MissingParameter("code"))?;
    let state = state.ok_or(RedirectError::MissingParameter("state"))?;
    Ok(Redirect::Code { code, state })
}

/// A running callback listener. Dropping it stops the thread and releases the port.
pub struct CallbackHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CallbackHandle {
    /// Bind `port` (0 for an ephemeral one) and start accepting redirects.
    pub fn bind(port: u16, requests: SyncSender<Request>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            thread::Builder::new()
                .name("auuki-oauth-callback".to_owned())
                .spawn(move || serve(listener, stop, requests))?
        };
        Ok(Self {
            addr,
            stop,
            thread: Some(thread),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The exact URI Strava must be configured with.
    pub fn redirect_uri(&self) -> String {
        format!("http://{}{}", self.addr, CALLBACK_PATH)
    }
}

impl Drop for CallbackHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake a listener that is about to block on accept; the flag then ends its loop.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(listener: TcpListener, stop: Arc<AtomicBool>, requests: SyncSender<Request>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => handle(stream, &requests),
            // Non-blocking: a quiet port must not spin, and stop must be observed.
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(POLL_INTERVAL);
            }
            Err(_) => thread::sleep(POLL_INTERVAL),
        }
    }
}

fn handle(mut stream: TcpStream, requests: &SyncSender<Request>) {
    // An accepted socket inherits non-blocking on some platforms; the read below expects to
    // block until the headers arrive.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buffer = vec![0u8; MAX_REQUEST_BYTES];
    let mut filled = 0;
    while filled < buffer.len() {
        match stream.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => {
                filled += read;
                if buffer[..filled]
                    .windows(4)
                    .any(|window| window == b"\r\n\r\n")
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let request = String::from_utf8_lossy(&buffer[..filled]);
    let line = request.lines().next().unwrap_or_default();
    let (status, body) = match parse_request_line(line) {
        Ok(Redirect::Code { code, state }) => {
            // A redirect is worth waiting for the worker to drain its queue.
            let _ = requests.send(Request::StravaRedirect { code, state });
            ("200 OK", PAGE_OK)
        }
        Ok(Redirect::Error { message }) => {
            let _ = requests.send(Request::StravaRejected { message });
            ("400 Bad Request", PAGE_ERROR)
        }
        Ok(Redirect::Ignored) | Err(_) => ("404 Not Found", PAGE_NOT_FOUND),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.shutdown(Shutdown::Both);
}

const PAGE_OK: &str =
    "<!doctype html><title>Auuki</title><p>Strava is connected. You can close this window.";
const PAGE_ERROR: &str = "<!doctype html><title>Auuki</title><p>Strava authorization was not completed. You can close this window.";
const PAGE_NOT_FOUND: &str = "<!doctype html><title>Auuki</title><p>Not found.";

/// A provider error description is untrusted text that ends up in a log through the failed
/// connect. Keep it short and free of control characters.
fn bound(message: String) -> String {
    message
        .chars()
        .take(200)
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Percent-decode one query value. `+` is the form-encoding for a space.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = |byte: u8| match byte {
                    b'0'..=b'9' => Some(byte - b'0'),
                    b'a'..=b'f' => Some(byte - b'a' + 10),
                    b'A'..=b'F' => Some(byte - b'A' + 10),
                    _ => None,
                };
                match (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high << 4 | low);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn parse(line: &str) -> Redirect {
        parse_request_line(line).expect("parsed")
    }

    #[test]
    fn a_successful_redirect_carries_the_code_and_state() {
        assert_eq!(
            parse("GET /oauth/strava?state=abc123&code=deadbeef HTTP/1.1"),
            Redirect::Code {
                code: "deadbeef".to_owned(),
                state: "abc123".to_owned(),
            }
        );
    }

    #[test]
    fn percent_escapes_and_plus_are_decoded() {
        assert_eq!(
            parse("GET /oauth/strava?code=a%2Fb%2Bc&state=x+y HTTP/1.1"),
            Redirect::Code {
                code: "a/b+c".to_owned(),
                state: "x y".to_owned(),
            }
        );
    }

    #[test]
    fn an_authorization_error_is_reported_with_its_description() {
        assert_eq!(
            parse(
                "GET /oauth/strava?error=access_denied&error_description=Denied+by+rider HTTP/1.1"
            ),
            Redirect::Error {
                message: "Denied by rider".to_owned(),
            }
        );
    }

    #[test]
    fn another_path_or_method_is_ignored_not_forwarded() {
        assert_eq!(
            parse("GET /favicon.ico?code=x&state=y HTTP/1.1"),
            Redirect::Ignored
        );
        assert_eq!(
            parse("POST /oauth/strava?code=x&state=y HTTP/1.1"),
            Redirect::Ignored
        );
    }

    #[test]
    fn an_untrusted_error_description_is_bounded_and_has_no_control_characters() {
        let long = "x".repeat(300);
        let line = format!(
            "GET /oauth/strava?error=access_denied&error_description={long}%0Aafter HTTP/1.1"
        );
        match parse(&line) {
            Redirect::Error { message } => {
                assert!(message.chars().count() <= 200);
                assert!(!message.contains('\n'));
            }
            other => panic!("expected an error redirect, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_state_is_an_error_so_the_shell_never_sees_it() {
        assert_eq!(
            parse_request_line("GET /oauth/strava?code=x HTTP/1.1"),
            Err(RedirectError::MissingParameter("state"))
        );
    }

    #[test]
    fn the_listener_forwards_a_real_browser_redirect() {
        let (tx, rx) = mpsc::sync_channel(1);
        let callback = CallbackHandle::bind(0, tx).expect("bind");
        let addr = callback.addr();

        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .write_all(
                b"GET /oauth/strava?code=code-1&state=state-1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .expect("write");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read");
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");

        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).expect("request"),
            Request::StravaRedirect {
                code: "code-1".to_owned(),
                state: "state-1".to_owned(),
            }
        );
    }
}
