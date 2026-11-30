//! The Home status strip: attached, detached, resyncing and service error.

use crate::State;
use crate::design::{CHROME, GRAY, HEADER_LABEL, RED, WHITE, YELLOW};
use crate::protocol::RpcError;
use rune::{Color, El, row, text};

/// A one-line state strip. Attached, detached, resyncing and error each read differently, and
/// every non-live state offers a retry.
pub(super) fn strip(s: &State) -> El {
    let (label, tint, retry) = status_state(s);
    let mut strip = row()
        .key("status-strip")
        .role("status")
        .label(label.clone())
        .w_full()
        .h(22.0)
        .fill(CHROME)
        .items_center()
        .justify_center()
        .child(text(label).font(HEADER_LABEL).color(tint));
    if retry {
        strip = strip.child(
            row()
                .key("status-retry")
                .role("button")
                .label("Retry connection")
                .focusable(true)
                .px(8.0)
                .h_full()
                .center()
                .on_press(|s: &mut State| s.retry())
                .child(text("RETRY").font(HEADER_LABEL).color(WHITE)),
        );
    }
    strip
}

fn status_state(s: &State) -> (String, Color, bool) {
    if let Some(error) = &s.service_error {
        (format!("SERVICE: {error}"), RED, false)
    } else if let Some(error) = s.last_error() {
        (format!("SERVICE ERROR: {}", error_label(error)), RED, true)
    } else if s.needs_resync() {
        ("OUT OF SYNC - RESYNCING".to_owned(), YELLOW, true)
    } else if !s.attached() {
        ("NO SERVICE - NOT ATTACHED".to_owned(), GRAY, true)
    } else {
        ("LIVE - SERVICE ATTACHED".to_owned(), GRAY, false)
    }
}

fn error_label(error: &RpcError) -> &'static str {
    match error {
        RpcError::Disconnected => "DISCONNECTED",
        RpcError::Io { .. } => "CONNECTION FAILED",
        RpcError::FrameTooLarge { .. } | RpcError::MalformedJson { .. } => "PROTOCOL ERROR",
        RpcError::NotAttached => "NOT ATTACHED",
        RpcError::Unauthorized => "UNAUTHORIZED",
    }
}
