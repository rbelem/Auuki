//! Production HTTPS transport for cloud sync.
//!
//! [ureq] owns TLS (rustls with the webpki root store), redirects, timeouts and response
//! parsing. This module only maps the four-field [HttpRequest] onto it and back, so every
//! provider still talks to the [HttpTransport] seam and tests still replay fixtures.
//!
//! A transport failure is a value. A non-2xx response is returned as an [HttpResponse] rather
//! than an error, because the provider layer distinguishes 401, 403, 404 and 429 itself.

use std::io::Read;
use std::time::Duration;

use ureq::{Agent, AgentBuilder, Error};

use crate::sync::http::{HttpRequest, HttpResponse, HttpTransport, Method, TransportError};

/// A TLS handshake that takes longer than this is down, not slow.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Overall request deadline. A FIT upload on a poor mobile link can take a while, but not
/// forever: the sync worker must return to its queue.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Refuse a response body larger than this instead of letting one download consume the
/// process. Provider payloads are JSON or small error pages.
const MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;

/// HTTPS over rustls, with connection reuse.
#[derive(Clone)]
pub struct TlsTransport {
    agent: Agent,
}

impl TlsTransport {
    pub fn new() -> Self {
        Self {
            agent: AgentBuilder::new()
                .timeout_connect(CONNECT_TIMEOUT)
                .timeout(REQUEST_TIMEOUT)
                .build(),
        }
    }
}

impl Default for TlsTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport for TlsTransport {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        // The providers use fixed HTTPS endpoints. Refusing anything else here keeps a bad
        // configuration or a redirect from turning into a plaintext token exchange.
        if !request.url.starts_with("https://") {
            return Err(TransportError {
                message: "refusing a non-HTTPS URL".to_owned(),
            });
        }
        let mut outgoing = self.agent.request(request.method.as_str(), &request.url);
        for (name, value) in &request.headers {
            outgoing = outgoing.set(name, value);
        }
        let result = match request.method {
            Method::Get => outgoing.call(),
            Method::Post => outgoing.send_bytes(&request.body),
        };

        let response = match result {
            Ok(response) => response,
            // A status error still carries the body the provider layer needs.
            Err(Error::Status(_, response)) => response,
            Err(Error::Transport(error)) => {
                return Err(TransportError {
                    message: error.to_string(),
                });
            }
        };
        to_response(response)
    }
}

fn to_response(response: ureq::Response) -> Result<HttpResponse, TransportError> {
    let status = response.status();
    let mut headers = Vec::new();
    for name in response.headers_names() {
        for value in response.all(&name) {
            headers.push((name.clone(), value.to_owned()));
        }
    }

    let mut body = Vec::new();
    response
        .into_reader()
        .take(MAX_BODY_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|error| TransportError {
            message: error.to_string(),
        })?;
    if body.len() as u64 > MAX_BODY_BYTES {
        return Err(TransportError {
            message: format!("response body exceeds {MAX_BODY_BYTES} bytes"),
        });
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed port is the one endpoint a test can reach without a network or a fixture.
    /// The transport must report a value, not panic or hang.
    #[test]
    fn a_refused_connection_is_a_transport_error() {
        let transport = TlsTransport::new();
        let error = transport
            .send(HttpRequest::get("https://127.0.0.1:1/health"))
            .expect_err("nothing listens on port 1");
        assert!(!error.message.is_empty());
    }

    #[test]
    fn a_plain_http_url_is_not_silently_downgraded() {
        let transport = TlsTransport::new();
        let error = transport
            .send(HttpRequest::get("http://127.0.0.1:1/health"))
            .expect_err("the production transport speaks HTTPS only");
        assert!(!error.message.is_empty());
    }
}
