//! The one link state machine for the trainer channel and every role link.
//!
//! The service used to carry two ideas of connection: the unused
//! `auuki_ble::device` machine and this crate's own assignments in `service::links`.
//! Ticket #37 moved the rules here, where the service applies them, and deleted the
//! duplicate.
//!
//! The machine is pure: it takes a wire status and an event and returns the next
//! status. The trainer thread and the role-link workers remain the effect
//! executors; this module decides every visible Connecting, Connected,
//! Disconnecting and Disconnected transition so two sources cannot disagree.
//!
//! Reconnect policy is the one difference between the two shapes (ADR-0001):
//! the trainer channel retries a dropout with bounded backoff, a role link never
//! retries. An intentional disconnect is never retried by either.
//!
//! Ordering that stays in the effect executor: the trainer resets before it
//! stops services and drops the GATT link (`6ee9082`, `23f02c8`). A state machine
//! cannot see a trainer, so it does not pretend to.

use crate::rpc::DeviceStatus;

/// Things that happen to a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// The rider asked to connect, or the trainer thread began a retry.
    ConnectRequested,
    /// GATT and service discovery succeeded.
    LinkEstablished,
    /// A connect attempt failed. After a bounded retry this is the final failure.
    LinkFailed,
    /// The remote dropped a live link.
    LinkLost,
    /// The rider asked to disconnect, or the core closed a link it no longer wants.
    DisconnectRequested,
    /// The radio thread reports the link closed. On a live status this is a
    /// terminal report, because the thread gives up when its reconnect budget ends.
    LinkClosed,
}

/// Whether a dropout is retried. The trainer channel retries; a role link does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconnect {
    Bounded,
    Never,
}

/// Pure reducer. A late or duplicate event returns the status unchanged.
pub fn transition(state: DeviceStatus, event: LinkEvent, reconnect: Reconnect) -> DeviceStatus {
    use DeviceStatus::{Connected, Connecting, Disconnected, Disconnecting};
    use LinkEvent::*;

    match (state, event) {
        // Only an idle link starts a connect. A second request while connecting or
        // connected is a duplicate, not a second connection.
        (Disconnected, ConnectRequested) => Connecting,
        (Connecting, LinkEstablished) | (Connected, LinkEstablished) => Connected,
        (Connecting, LinkFailed) => Disconnected,

        // A dropout. The policy is the ADR-0001 distinction between the two shapes.
        (Connected, LinkLost) => match reconnect {
            Reconnect::Bounded => Connecting,
            Reconnect::Never => Disconnected,
        },

        // An intentional disconnect can interrupt an attempt as well as a live link.
        (Connecting | Connected, DisconnectRequested) => Disconnecting,

        // The radio thread's terminal report. A live status means the thread gave
        // up or the core abandoned the link, so every path lands Disconnected.
        (Connecting | Connected | Disconnecting, LinkClosed) => Disconnected,

        // A late close cannot resurrect a link that is already down, and a dropout
        // during an intentional disconnect is the expected close arriving later.
        _ => state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeviceStatus::{Connected, Connecting, Disconnected, Disconnecting};

    #[test]
    fn a_connect_goes_connecting_then_connected() {
        let connecting = transition(
            Disconnected,
            LinkEvent::ConnectRequested,
            Reconnect::Bounded,
        );
        assert_eq!(connecting, Connecting);
        assert_eq!(
            transition(connecting, LinkEvent::LinkEstablished, Reconnect::Bounded),
            Connected
        );
        assert_eq!(
            transition(connecting, LinkEvent::ConnectRequested, Reconnect::Bounded),
            Connecting,
            "a double connect is ignored"
        );
    }

    #[test]
    fn a_failed_connect_never_retries() {
        assert_eq!(
            transition(Connecting, LinkEvent::LinkFailed, Reconnect::Bounded),
            Disconnected
        );
        assert_eq!(
            transition(Disconnected, LinkEvent::LinkFailed, Reconnect::Bounded),
            Disconnected
        );
    }

    #[test]
    fn a_trainer_dropout_reconnects_once_then_fails() {
        assert_eq!(
            transition(Connected, LinkEvent::LinkLost, Reconnect::Bounded),
            Connecting
        );
        assert_eq!(
            transition(Connecting, LinkEvent::LinkEstablished, Reconnect::Bounded),
            Connected
        );
        assert_eq!(
            transition(Connected, LinkEvent::LinkLost, Reconnect::Bounded),
            Connecting
        );
        assert_eq!(
            transition(Connecting, LinkEvent::LinkFailed, Reconnect::Bounded),
            Disconnected
        );
    }

    #[test]
    fn a_role_link_dropout_is_terminal() {
        assert_eq!(
            transition(Connected, LinkEvent::LinkLost, Reconnect::Never),
            Disconnected
        );
    }

    #[test]
    fn an_intentional_disconnect_never_reconnects() {
        for status in [Connecting, Connected] {
            assert_eq!(
                transition(status, LinkEvent::DisconnectRequested, Reconnect::Bounded),
                Disconnecting
            );
        }
        assert_eq!(
            transition(Disconnecting, LinkEvent::LinkLost, Reconnect::Bounded),
            Disconnecting,
            "a late dropout is the expected close, not a reason to reconnect"
        );
        assert_eq!(
            transition(Disconnecting, LinkEvent::LinkClosed, Reconnect::Bounded),
            Disconnected
        );
        assert_eq!(
            transition(Disconnected, LinkEvent::LinkLost, Reconnect::Bounded),
            Disconnected
        );
    }

    #[test]
    fn a_terminal_report_from_the_radio_always_lands_disconnected() {
        for status in [Connecting, Connected, Disconnecting, Disconnected] {
            assert_eq!(
                transition(status, LinkEvent::LinkClosed, Reconnect::Never),
                Disconnected
            );
        }
    }
}
