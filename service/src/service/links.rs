//! The core's view of Bluetooth links: the trainer and every role link.
//!
//! The session reducer knows nothing about a radio; this module owns the part of the
//! wire state that mirrors one. A trainer link carries a status and the name the rider
//! sees; a role link adds a slot per role and the last reading it reported, which the
//! metric merge consumes. Separated from the session so a link bug and a reducer bug
//! cannot hide in the same file.

use auuki_ble::ControlMessage;
use auuki_domain::physics::PowerQuery;

use crate::metrics::{remove_slot, resolve, update_slot, SensorReading};
use crate::radio::{role_from_ble, RadioRequest};
use crate::rpc::{DeviceRole, DeviceSlot, DeviceStatus, ServiceEventBody, Target};

use super::Core;

impl Core {
    /// A trainer tick is held as its own reading, so the metric merge sees the
    /// trainer's power. The session reducer still owns auto-pause and auto-start.
    pub(super) fn trainer_power(&mut self, power: i32) {
        match self.readings.entry(DeviceRole::Controllable) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                if let SensorReading::Trainer { power_watts, .. } = entry.get_mut() {
                    *power_watts = Some(power);
                }
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(SensorReading::Trainer {
                    power_watts: Some(power),
                    cadence_rpm: None,
                    speed_kph: None,
                    heart_rate_bpm: None,
                });
            }
        }
        self.refresh_metrics();
    }

    /// Record one role link's report. The reading is already tagged with the role
    /// that produced it, so a role without a codec cannot reach this point. A
    /// missing measurement stays absent, so a silent higher-priority link cannot
    /// hide a live lower-priority one.
    pub(super) fn sensor_sample(&mut self, reading: SensorReading) {
        self.readings.insert(role_from_ble(reading.role()), reading);
        self.refresh_metrics();
    }

    /// Turn controller input into session commands against the core's current
    /// target and watch status. A controller role never touches metrics: its
    /// readings are commands by design.
    pub(super) fn sensor_control(&mut self, control: ControlMessage) {
        let commands =
            crate::controls::commands(&control, self.control.target, self.session.watch_status);
        for command in commands {
            self.apply(command);
        }
    }

    /// The R-R intervals the heart-rate link last reported, in seconds.
    /// The next recorded sample writes them, the way the PWA's `db.rrInterval`
    /// did: the series is the strap's latest report, not an accumulator.
    pub(super) fn rr_interval_s(&self) -> Vec<f64> {
        match self.readings.get(&auuki_protocol::DeviceRole::HeartRate) {
            Some(SensorReading::HeartRate { rr_interval_s, .. }) => rr_interval_s.clone(),
            _ => Vec::new(),
        }
    }

    /// Rebuild the live sample from what actually reported. Distance, slope, gear
    /// and the statistics belong to the service, so `set_metrics` writes them.
    fn refresh_metrics(&mut self) {
        let readings: Vec<SensorReading> = self.readings.values().cloned().collect();
        let previous = self.metrics.unwrap_or_default();
        let mut metrics = resolve(&readings);
        metrics.distance_km = previous.distance_km;
        metrics.slope_pct = previous.slope_pct;
        // A Sim target and no speed sensor: the resistance model turns the rider's power and
        // mass into the speed the trainer would simulate. Other modes keep speed absent.
        if metrics.speed_kph.is_none() {
            if let (Some(Target::Sim { grade_pct }), Some(power)) =
                (self.control.target, metrics.power_watts)
            {
                if let Some(speed) = self.physics.power_to_max_speed(PowerQuery {
                    power: f64::from(power),
                    slope: Some(f64::from(grade_pct) / 100.0),
                    ..PowerQuery::default()
                }) {
                    metrics.speed_kph = Some(speed * 3.6);
                }
            }
        }
        self.set_metrics(metrics);
    }

    /// Ask the trainer thread to connect. A build without a trainer radio says so
    /// instead of leaving the client on a spinner.
    pub(super) fn connect(&mut self, request: RadioRequest) {
        if self
            .radio
            .as_ref()
            .and_then(|radios| radios.trainer.as_ref())
            .is_none()
        {
            eprintln!("connect refused: this build has no trainer radio");
            self.device.status = DeviceStatus::Disconnected;
            self.device.name = None;
            self.publish_device();
            return;
        }
        self.device.status = DeviceStatus::Connecting;
        self.device.name = None;
        self.publish_device();
        if !self.request_radio(request) {
            self.trainer_disconnected();
        }
    }

    /// Add a role link. The slot is live before the adapter answers, so a client sees
    /// the intent; `CoreMsg::SensorConnected` completes it and `SensorDisconnected`
    /// drops it again.
    pub(super) fn connect_role(&mut self, id: String, role: DeviceRole) {
        if self
            .radio
            .as_ref()
            .and_then(|radios| radios.sensors.as_ref())
            .is_none()
        {
            eprintln!("connect refused: this build has no sensor radio");
            return;
        }
        // One live link per role: a new id for the same role replaces the old link.
        let replaced = self
            .device
            .devices
            .iter()
            .find(|slot| slot.role == role && slot.id != id)
            .map(|slot| slot.id.clone());
        if let Some(replaced) = replaced {
            let _ = self.request_radio(RadioRequest::DisconnectId(replaced));
            // The old link's last report goes with it; the new one has not spoken yet.
            if self.readings.remove(&role).is_some() {
                self.refresh_metrics();
            }
        }
        update_slot(
            &mut self.device.devices,
            DeviceSlot {
                id: id.clone(),
                role,
                status: DeviceStatus::Connecting,
                name: None,
            },
        );
        self.publish_device();
        if !self.request_radio(RadioRequest::ConnectRole {
            id: id.clone(),
            role,
        }) {
            self.link_disconnected(&id);
        }
    }

    pub(super) fn disconnect(&mut self) {
        if self.device.status == DeviceStatus::Disconnected {
            return;
        }
        self.device.status = DeviceStatus::Disconnecting;
        self.publish_device();
        if !self.request_radio(RadioRequest::Disconnect) {
            self.trainer_disconnected();
        }
    }

    /// Drop one role link by id. The slot turns Disconnecting until its worker reports
    /// the link down, so a close that fails stays visible instead of being assumed.
    pub(super) fn disconnect_id(&mut self, id: &str) {
        let Some(slot) = self.device.devices.iter_mut().find(|slot| slot.id == id) else {
            return;
        };
        slot.status = DeviceStatus::Disconnecting;
        self.publish_device();
        if !self.request_radio(RadioRequest::DisconnectId(id.to_string())) {
            self.link_disconnected(id);
        }
    }

    pub(super) fn scan(&mut self) {
        if self.device.status != DeviceStatus::Disconnected {
            let devices = self.devices.clone();
            self.publish(ServiceEventBody::Devices(devices));
            return;
        }
        if !self.request_radio(RadioRequest::Scan) {
            // No radio in this build: an empty list is the honest answer.
            self.publish(ServiceEventBody::Devices(Vec::new()));
        }
    }

    /// A trainer link came up. A link that came up after the rider cancelled it is
    /// closed, not adopted: the core owns the intent. A reconnect of a link the core
    /// already believes in changes nothing visible, so it publishes nothing.
    pub(super) fn on_device_connected(&mut self, name: String) {
        match self.device.status {
            DeviceStatus::Connecting | DeviceStatus::Connected => {
                let unchanged = self.device.status == DeviceStatus::Connected
                    && self.device.name.as_deref() == Some(name.as_str());
                if !unchanged {
                    self.device.status = DeviceStatus::Connected;
                    self.device.name = Some(name);
                    self.publish_device();
                }
                // A reconnect leaves the trainer's control point reset; the
                // authoritative target is written again on every link-up.
                self.resend_target();
            }
            DeviceStatus::Disconnecting | DeviceStatus::Disconnected => {
                eprintln!("trainer connected after the rider left; closing it");
                let _ = self.request_radio(RadioRequest::Disconnect);
            }
        }
    }

    /// The trainer link is down: its slot and reading go. Role links are independent
    /// and stay up.
    pub(super) fn trainer_disconnected(&mut self) {
        if self.device.status == DeviceStatus::Disconnected && self.device.name.is_none() {
            return;
        }
        self.device.status = DeviceStatus::Disconnected;
        self.device.name = None;
        self.publish_device();
        if self.readings.remove(&DeviceRole::Controllable).is_some() {
            self.refresh_metrics();
        }
    }

    /// A role link came up. A link the core no longer knows about is closed instead of
    /// adopted, the same rule the trainer follows when the rider has left.
    pub(super) fn link_connected(&mut self, id: &str, name: String) {
        let Some(slot) = self.device.devices.iter_mut().find(|slot| slot.id == id) else {
            let _ = self.request_radio(RadioRequest::DisconnectId(id.to_string()));
            return;
        };
        slot.status = DeviceStatus::Connected;
        slot.name = Some(name);
        self.publish_device();
    }

    /// A role link is down: drop its slot and its last reading, and republish both.
    pub(super) fn link_disconnected(&mut self, id: &str) {
        let role = self
            .device
            .devices
            .iter()
            .find(|slot| slot.id == id)
            .map(|slot| slot.role);
        remove_slot(&mut self.device.devices, id);
        if let Some(role) = role {
            self.publish_device();
            if self.readings.remove(&role).is_some() {
                self.refresh_metrics();
            }
        }
    }

    /// Publish the current device state. Callers mutate it in place, so there is no
    /// equality check to hide a changed slot list.
    fn publish_device(&mut self) {
        self.publish(ServiceEventBody::Device(self.device.clone()));
    }

    /// Send one request to the thread that owns it: role links and the trainer have
    /// separate threads and separate channels.
    fn request_radio(&self, request: RadioRequest) -> bool {
        let Some(radios) = &self.radio else {
            return false;
        };
        let handle = match &request {
            RadioRequest::ConnectRole { .. } | RadioRequest::DisconnectId(_) => {
                radios.sensors.as_ref()
            }
            RadioRequest::Scan
            | RadioRequest::ConnectFirst
            | RadioRequest::Connect(_)
            | RadioRequest::Disconnect
            | RadioRequest::SetTarget(_) => radios.trainer.as_ref(),
        };
        let Some(handle) = handle else {
            return false;
        };
        if let Err(error) = handle.send(request) {
            eprintln!("radio thread is gone: {error}");
            return false;
        }
        true
    }
}
