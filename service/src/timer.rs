//! The authoritative 1-second clock.
//!
//! A plain OS thread, independent of any UI and of the platform runtime. Each
//! tick is scheduled from the start instant, so the clock does not drift by the
//! duration of the work between ticks.

use std::sync::mpsc::SyncSender;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::service::CoreMsg;

/// Spawn the clock. It stops when the core inbox is closed.
pub fn spawn_timer(inbox: SyncSender<CoreMsg>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("auuki-timer".to_string())
        .spawn(move || {
            let start = Instant::now();
            let mut tick = 0u64;

            loop {
                tick += 1;
                let deadline = start + Duration::from_secs(tick);
                if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                    thread::sleep(wait);
                }
                if inbox.send(CoreMsg::Tick { tick }).is_err() {
                    break;
                }
            }
        })
        .expect("spawn timer thread")
}
