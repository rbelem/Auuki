//! The BLE connection machine.
//!
//! States are the JS `Status` vocabulary from `src/ble/enums.js`; `Connected`
//! carries the [`SetupPlan`] it started, so "connected" cannot be a state that
//! forgot what it set up.
//!
//! Invariants that come from historical fixes, and where they live:
//!
//! - **One control service.** [`crate::profile::select_control`] picks FTMS over
//!   FEC over WCPS. It is not a rule the machine has to remember.
//! - **Heart rate does not end setup** (1b3d458). Because the plan is computed in
//!   one pass, there is no early return to get wrong.
//! - **No reconnect after an intentional disconnect.** The machine distinguishes
//!   the two ways a link ends: [`DeviceEvent::LinkClosed`] is the expected end of
//!   [`DeviceEvent::DisconnectRequested`] and is only accepted while
//!   `Disconnecting`; [`DeviceEvent::LinkLost`] is a dropout and is only accepted
//!   while `Connected`. A dropout therefore cannot happen after a user disconnect,
//!   and a failed reconnect lands in `Disconnected` instead of retrying forever.
//! - **Disconnect ordering.** Reset the trainer first (6ee9082; FTMS reset takes
//!   about a second), then stop each started service (23f02c8), then drop the GATT
//!   link. [`Effect`] order is the execution order.

use crate::profile::{plan_services, ControlService, ServiceKind, ServiceProfile, SetupPlan};

/// Connection state. Mirrors `Status` in `src/ble/enums.js`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceState {
    Disconnected,
    Scanning,
    /// Connecting, or reconnecting after a dropout.
    Connecting,
    Connected(SetupPlan),
    Disconnecting,
}

/// Things that happen to a device link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceEvent {
    /// The user asked to look for a device.
    ScanRequested,
    /// The user left the device chooser.
    ScanStopped,
    /// Connect to the chosen (or scanned) device.
    ConnectRequested,
    /// GATT connected and primary services discovered.
    LinkEstablished(ServiceProfile),
    /// The connection or service discovery failed.
    LinkFailed(LinkError),
    /// The remote dropped the link while the device was in use.
    LinkLost,
    /// The link closed. Expected only after [`DeviceEvent::DisconnectRequested`].
    LinkClosed,
    /// The user asked to disconnect.
    DisconnectRequested,
}

/// Why a connection attempt ended without a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    Timeout,
    Refused,
    AdapterUnavailable,
    /// The device offered none of the services this crate can drive.
    NoSupportedService,
}

/// Work the platform shell performs, in order. The machine returns the list; it
/// does none of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    StartScan,
    StopScan,
    ConnectGatt,
    SetupServices(SetupPlan),
    /// FTMS command 0x01, or nothing on protocols without a reset.
    ResetTrainer,
    StopService(ServiceKind),
    DisconnectGatt,
    Report(LinkError),
}

/// Pure reducer. An event whose guard fails returns the state unchanged with no
/// effects, like a disabled Quint action.
pub fn transition(state: DeviceState, event: DeviceEvent) -> (DeviceState, Vec<Effect>) {
    use DeviceEvent::*;
    use DeviceState::*;

    match (state, event) {
        (Disconnected, ScanRequested) => (Scanning, vec![Effect::StartScan]),
        (Scanning, ScanStopped) => (Disconnected, vec![Effect::StopScan]),

        // Double connect is forbidden: only an idle or scanning machine starts one.
        (Disconnected, ConnectRequested) | (Scanning, ConnectRequested) => {
            let mut effects = Vec::new();
            if state == Scanning {
                effects.push(Effect::StopScan);
            }
            effects.push(Effect::ConnectGatt);
            (Connecting, effects)
        }

        (Connecting, LinkEstablished(profile)) => {
            let plan = plan_services(&profile);
            if !plan.drives_trainer_or_power() {
                // The JS shell stays connected and lets the UI report the device;
                // it does not silently retry. Keep that, but say why.
                (
                    Connected(plan),
                    vec![Effect::Report(LinkError::NoSupportedService)],
                )
            } else {
                (Connected(plan), vec![Effect::SetupServices(plan)])
            }
        }

        // A failed connect lands in Disconnected with no retry, matching the JS
        // catch block. Auto-reconnect belongs to dropouts, not to user connects.
        (Connecting, LinkFailed(error)) => (Disconnected, vec![Effect::Report(error)]),

        // Intentional disconnect: reset, stop every started service, drop the link.
        (Connected(plan), DisconnectRequested) => (Disconnecting, shutdown_effects(&plan)),

        // The expected close of an intentional disconnect. A late LinkClosed in
        // Disconnecting is the completion, never a reason to reconnect.
        (Disconnecting, LinkClosed) => (Disconnected, Vec::new()),

        // A dropout. Only a connected link can be lost, so this can never follow an
        // intentional disconnect. One attempt; a failure lands in Disconnected.
        (Connected(_), LinkLost) => (Connecting, vec![Effect::ConnectGatt]),

        // Everything else is a late or duplicate event: scanning while connected,
        // disconnecting while idle, a second LinkLost while already reconnecting.
        _ => (state, Vec::new()),
    }
}

/// Reset first, then stop, then disconnect. Order is the contract; see the module
/// docs for the commits behind it.
fn shutdown_effects(plan: &SetupPlan) -> Vec<Effect> {
    let mut effects = Vec::new();
    if matches!(plan.control, Some(ControlService::Ftms)) {
        effects.push(Effect::ResetTrainer);
    }
    for service in plan.services() {
        effects.push(Effect::StopService(service));
    }
    effects.push(Effect::DisconnectGatt);
    effects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uuids::GattService;

    fn connected(services: &[GattService]) -> DeviceState {
        let profile = ServiceProfile::from_services(services.iter().copied());
        let (state, effects) = transition(
            DeviceState::Connecting,
            DeviceEvent::LinkEstablished(profile),
        );
        assert!(matches!(effects.last(), Some(Effect::SetupServices(_))));
        state
    }

    #[test]
    fn scanning_connects_and_a_double_connect_is_ignored() {
        let (scanning, effects) = transition(DeviceState::Disconnected, DeviceEvent::ScanRequested);
        assert_eq!(scanning, DeviceState::Scanning);
        assert_eq!(effects, vec![Effect::StartScan]);

        let (connecting, effects) = transition(scanning, DeviceEvent::ConnectRequested);
        assert_eq!(connecting, DeviceState::Connecting);
        assert_eq!(effects, vec![Effect::StopScan, Effect::ConnectGatt]);

        let (still, effects) = transition(connecting, DeviceEvent::ConnectRequested);
        assert_eq!(still, DeviceState::Connecting);
        assert!(effects.is_empty());

        let connected = connected(&[GattService::FitnessMachine]);
        let (still, effects) = transition(connected, DeviceEvent::ConnectRequested);
        assert_eq!(still, connected);
        assert!(effects.is_empty());
    }

    #[test]
    fn a_failed_connect_does_not_retry() {
        let (state, effects) = transition(
            DeviceState::Connecting,
            DeviceEvent::LinkFailed(LinkError::Timeout),
        );
        assert_eq!(state, DeviceState::Disconnected);
        assert_eq!(effects, vec![Effect::Report(LinkError::Timeout)]);
    }

    #[test]
    fn a_dropout_reconnects_once_then_stops() {
        let state = connected(&[GattService::FitnessMachine]);
        let (reconnecting, effects) = transition(state, DeviceEvent::LinkLost);
        assert_eq!(reconnecting, DeviceState::Connecting);
        assert_eq!(effects, vec![Effect::ConnectGatt]);

        let (lost, effects) = transition(
            reconnecting,
            DeviceEvent::LinkFailed(LinkError::Refused),
        );
        assert_eq!(lost, DeviceState::Disconnected);
        assert_eq!(effects, vec![Effect::Report(LinkError::Refused)]);

        let (lost, effects) = transition(lost, DeviceEvent::LinkLost);
        assert_eq!(lost, DeviceState::Disconnected);
        assert!(effects.is_empty());
    }

    // The whole point of separating LinkLost from LinkClosed.
    #[test]
    fn an_intentional_disconnect_never_reconnects() {
        let state = connected(&[GattService::FitnessMachine]);
        let (disconnecting, _) = transition(state, DeviceEvent::DisconnectRequested);
        assert!(matches!(disconnecting, DeviceState::Disconnecting));

        let (still, effects) = transition(disconnecting, DeviceEvent::LinkLost);
        assert_eq!(still, DeviceState::Disconnecting);
        assert!(effects.is_empty());

        let (gone, effects) = transition(disconnecting, DeviceEvent::LinkClosed);
        assert_eq!(gone, DeviceState::Disconnected);
        assert!(effects.is_empty());

        let (gone, effects) = transition(gone, DeviceEvent::LinkLost);
        assert!(effects.is_empty());
        assert_eq!(gone, DeviceState::Disconnected);
    }

    #[test]
    fn disconnect_resets_the_trainer_before_stopping_and_drops_the_link_last() {
        let state = connected(&[GattService::Battery, GattService::HeartRate, GattService::FitnessMachine]);
        let (_, effects) = transition(state, DeviceEvent::DisconnectRequested);

        let reset = effects
            .iter()
            .position(|effect| *effect == Effect::ResetTrainer)
            .expect("FTMS trainers are reset on disconnect");
        let first_stop = effects
            .iter()
            .position(|effect| matches!(effect, Effect::StopService(_)))
            .expect("services are stopped");
        assert!(reset < first_stop, "reset must precede stop: {effects:?}");
        assert_eq!(effects.last(), Some(&Effect::DisconnectGatt));
        assert_eq!(
            effects
                .iter()
                .filter(|effect| matches!(effect, Effect::StopService(_)))
                .count(),
            3,
            "every started service is stopped: {effects:?}"
        );
    }

    #[test]
    fn a_controller_without_ftms_is_disconnected_without_a_reset() {
        let state = connected(&[GattService::Fec]);
        let (_, effects) = transition(state, DeviceEvent::DisconnectRequested);
        assert!(!effects.contains(&Effect::ResetTrainer));
        assert_eq!(effects.last(), Some(&Effect::DisconnectGatt));
    }

    #[test]
    fn an_unsupported_device_reports_instead_of_setting_up() {
        let (state, effects) = transition(
            DeviceState::Connecting,
            DeviceEvent::LinkEstablished(ServiceProfile::default()),
        );
        assert_eq!(state, DeviceState::Connected(SetupPlan::default()));
        assert_eq!(
            effects,
            vec![Effect::Report(LinkError::NoSupportedService)]
        );
    }
}
