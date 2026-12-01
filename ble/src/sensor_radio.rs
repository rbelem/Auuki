//! Several sensor links at once, behind the `radio` feature.
//!
//! Trainer control keeps its own shape in [`crate::radio::TrainerRadio`]: one link,
//! one control service, writes. This is the other shape: N independent read-only
//! links keyed by platform id, each subscribed to its own measurement
//! characteristic. The first device it carries is the Polar H10, a Heart Rate
//! Service strap at 0x180D with measurements at 0x2A37.
//!
//! Every role with a codec connects: heart rate, speed/cadence, a standalone
//! power meter, SmO2, core temperature, OpenBikeControl and the Race Controller.
//! A role with no codec (only [`DeviceRole::Generic`] today) answers
//! `SourceError::DeviceNotFound`, so a caller cannot believe a link is live for a
//! role the crate cannot decode. The same rule keeps [`SensorRadio::scan`] honest:
//! it reports the role the advertisement implies.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use btleplug::api::{Central, Characteristic, Peripheral as _, ValueNotification, WriteType};
use btleplug::platform::Peripheral;
use futures::stream::Stream;
use futures::StreamExt;

use crate::radio::SENSOR_SCAN_SERVICES;
use crate::radio::{adapter, advertised_profile, discover, local_name, runtime, transport};
use crate::source::{ControlMessage, DeviceInfo, LinkEvent, SensorReading, SourceError};
use crate::uuids::GattCharacteristic;
use crate::DeviceRole;

/// One pending notification read, per link, for the shared-deadline select.
type Pending<'a> = Pin<Box<dyn Future<Output = (String, Option<ValueNotification>)> + Send + 'a>>;

/// Every sensor link the adapter is holding.
pub struct SensorRadio {
    runtime: tokio::runtime::Runtime,
    links: BTreeMap<String, SensorLink>,
}

struct SensorLink {
    name: String,
    peripheral: Peripheral,
    measurement: Characteristic,
    notifications: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
    derived: crate::cscs::CadenceSpeed,
    /// Derived when a Race Controller link completes its handshake.
    session: Option<crate::rcs_crypto::Session>,
}

impl SensorRadio {
    /// Open the adapter handle. A runtime, not a connection: links are added by
    /// [`SensorRadio::connect`].
    pub fn new() -> Result<Self, SourceError> {
        Ok(Self {
            runtime: runtime()?,
            links: BTreeMap::new(),
        })
    }

    /// Every peripheral advertising one of the PWA's services, bounded by
    /// `timeout`. Each result carries the role its advertisement implies.
    pub fn scan(&mut self, timeout: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        let Self { runtime, .. } = self;
        runtime.block_on(async {
            let adapter = adapter().await?;
            let found = discover(&adapter, None, &SENSOR_SCAN_SERVICES, timeout).await;
            let _ = adapter.stop_scan().await;
            let mut devices = Vec::new();
            for (id, peripheral) in found? {
                let name = local_name(&peripheral).await.unwrap_or_else(|| id.clone());
                let role = crate::profile::infer_role(&advertised_profile(&peripheral).await);
                devices.push(DeviceInfo { id, name, role });
            }
            Ok(devices)
        })
    }

    /// Connect to `id`, discover its services, and subscribe to the measurement
    /// characteristic for `role`. Returns the advertised name. Idempotent: a second
    /// connect to a live id returns the name without touching the link.
    pub fn connect(
        &mut self,
        id: &str,
        role: DeviceRole,
        timeout: Duration,
    ) -> Result<String, SourceError> {
        if let Some(link) = self.links.get(id) {
            return Ok(link.name.clone());
        }
        let characteristic = measurement_characteristic(role).ok_or(SourceError::DeviceNotFound)?;
        let Self { runtime, links } = self;
        let (peripheral, name, measurement, notifications, session) = runtime.block_on(async {
            let adapter = adapter().await?;
            let found = discover(&adapter, Some(id), &SENSOR_SCAN_SERVICES, timeout).await;
            let _ = adapter.stop_scan().await;
            let Some((_, peripheral)) = found?.into_iter().find(|(found, _)| found == id) else {
                return Err(SourceError::DeviceNotFound);
            };
            let name = local_name(&peripheral)
                .await
                .unwrap_or_else(|| id.to_owned());
            peripheral.connect().await.map_err(transport)?;
            peripheral.discover_services().await.map_err(transport)?;
            let wanted = characteristic.uuid();
            let found = peripheral
                .characteristics()
                .into_iter()
                .find(|found| found.uuid.as_u128() == wanted);
            let Some(measurement) = found else {
                let _ = peripheral.disconnect().await;
                return Err(SourceError::DeviceNotFound);
            };

            if role == DeviceRole::RaceController {
                let control =
                    characteristic_with(&peripheral, crate::uuids::RACE_CONTROLLER_CONTROL_POINT)?;
                let response =
                    characteristic_with(&peripheral, crate::uuids::RACE_CONTROLLER_RESPONSE)?;
                peripheral.subscribe(&response).await.map_err(transport)?;
                peripheral
                    .subscribe(&measurement)
                    .await
                    .map_err(transport)?;
                let mut notifications: Pin<Box<dyn Stream<Item = ValueNotification> + Send>> =
                    peripheral.notifications().await.map_err(transport)?;

                let handshake = crate::rcs_crypto::Handshake::new().map_err(|error| {
                    SourceError::Transport(format!("race controller key: {error}"))
                })?;
                peripheral
                    .write(&control, &handshake.start(), WriteType::WithResponse)
                    .await
                    .map_err(transport)?;

                let session = tokio::time::timeout(Duration::from_secs(5), async {
                    loop {
                        match notifications.next().await {
                            Some(notification)
                                if notification.uuid.as_u128()
                                    == crate::uuids::RACE_CONTROLLER_RESPONSE =>
                            {
                                return handshake.finish(&notification.value).map_err(|error| {
                                    SourceError::Transport(format!(
                                        "race controller handshake: {error}"
                                    ))
                                });
                            }
                            Some(_) => continue,
                            None => return Err(SourceError::LinkClosed),
                        }
                    }
                })
                .await
                .map_err(|_| {
                    SourceError::Transport("race controller handshake timed out".to_owned())
                })??;
                return Ok((peripheral, name, measurement, notifications, Some(session)));
            }

            peripheral
                .subscribe(&measurement)
                .await
                .map_err(transport)?;
            let notifications = match peripheral.notifications().await {
                Ok(stream) => stream,
                Err(error) => {
                    let _ = peripheral.disconnect().await;
                    return Err(transport(error));
                }
            };
            Ok((peripheral, name, measurement, notifications, None))
        })?;
        links.insert(
            id.to_owned(),
            SensorLink {
                name: name.clone(),
                peripheral,
                measurement,
                notifications,
                derived: crate::cscs::CadenceSpeed::default(),
                session,
            },
        );
        Ok(name)
    }

    /// One event per link that notified within `wait`, all links sharing one
    /// deadline. A reading and a controller report are both events. A link whose
    /// stream has ended is dropped; when the last link goes, this reports
    /// `LinkClosed`.
    pub fn poll_events(&mut self, wait: Duration) -> Result<Vec<LinkEvent>, SourceError> {
        if self.links.is_empty() {
            return Err(SourceError::LinkClosed);
        }
        let Self { runtime, links } = self;
        let deadline = Instant::now() + wait;
        let mut events = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut ended: Vec<String> = Vec::new();
        while seen.len() + ended.len() < links.len() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let resolved = runtime.block_on(async {
                let pending: Vec<Pending<'_>> = links
                    .iter_mut()
                    .filter(|(id, _)| !seen.contains(*id) && !ended.contains(*id))
                    .map(|(id, link)| {
                        Box::pin(async move { (id.clone(), link.notifications.next().await) })
                            as Pending<'_>
                    })
                    .collect();
                if pending.is_empty() {
                    return None;
                }
                match tokio::time::timeout(remaining, futures::future::select_all(pending)).await {
                    Ok(((id, notification), _, _)) => Some((id, notification)),
                    Err(_elapsed) => None,
                }
            });
            let Some((id, notification)) = resolved else {
                break;
            };
            match notification {
                None => ended.push(id),
                Some(notification) => {
                    if let Some(link) = links.get_mut(&id) {
                        if let Some(event) = decode_notification(
                            link.measurement.uuid.as_u128(),
                            &notification.value,
                            &mut link.derived,
                            link.session.as_ref(),
                        )? {
                            events.push(event);
                        }
                    }
                    seen.push(id);
                }
            }
        }
        for id in ended {
            links.remove(&id);
        }
        if links.is_empty() {
            return Err(SourceError::LinkClosed);
        }
        Ok(events)
    }

    /// Drop one link. Sensors have nothing to reset, unlike a trainer's control point.
    pub fn close(&mut self, id: &str) -> Result<(), SourceError> {
        let Some(link) = self.links.remove(id) else {
            return Err(SourceError::DeviceNotFound);
        };
        self.runtime
            .block_on(link.peripheral.disconnect())
            .map_err(transport)
    }

    /// Drop every link, reporting each failure instead of stopping at the first one.
    pub fn close_all(&mut self) {
        let ids: Vec<String> = self.links.keys().cloned().collect();
        for id in ids {
            if let Err(error) = self.close(&id) {
                eprintln!("sensor radio: close {id} failed: {error}");
            }
        }
    }

    /// True while a link for `id` is held.
    pub fn is_connected(&self, id: &str) -> bool {
        self.links.contains_key(id)
    }
}

/// The measurement characteristic `role` subscribes to, or `None` when this
/// module has no codec for that role.
fn measurement_characteristic(role: DeviceRole) -> Option<GattCharacteristic> {
    if !role.has_measurement_codec() {
        return None;
    }
    match role {
        DeviceRole::HeartRate => Some(GattCharacteristic::HeartRateMeasurement),
        DeviceRole::SpeedCadence => Some(GattCharacteristic::SpeedCadenceMeasurement),
        DeviceRole::PowerMeter => Some(GattCharacteristic::CyclingPowerMeasurement),
        DeviceRole::SmO2 => Some(GattCharacteristic::SmO2SensorData),
        DeviceRole::CoreTemp => Some(GattCharacteristic::CoreBodyTemperature),
        DeviceRole::OpenBikeControl => Some(GattCharacteristic::OpenBikeControlButtonState),
        DeviceRole::RaceController => Some(GattCharacteristic::RaceControllerMeasurement),
        DeviceRole::Controllable | DeviceRole::Generic => None,
    }
}

/// One notification, decoded by the characteristic it arrived on.
///
/// A role with no decoder yields `Ok(None)`: the link is live, but the value is
/// not an input the session can use.
/// Find one characteristic by its 128-bit UUID.
fn characteristic_with(peripheral: &Peripheral, uuid: u128) -> Result<Characteristic, SourceError> {
    peripheral
        .characteristics()
        .into_iter()
        .find(|found| found.uuid.as_u128() == uuid)
        .ok_or(SourceError::DeviceNotFound)
}

/// Decode one notification, decrypting Race Controller frames when the link has a
/// derived session. A frame that fails authentication is dropped, not guessed.
fn decode_notification(
    uuid: u128,
    value: &[u8],
    derived: &mut crate::cscs::CadenceSpeed,
    session: Option<&crate::rcs_crypto::Session>,
) -> Result<Option<LinkEvent>, SourceError> {
    if uuid == crate::uuids::RACE_CONTROLLER_MEASUREMENT {
        let plain;
        let bytes = match session {
            Some(session) => match session.decrypt(value) {
                Ok(decrypted) => {
                    plain = decrypted;
                    plain.as_slice()
                }
                Err(_) => return Ok(None),
            },
            None => value,
        };
        return Ok(match crate::race_controller::decode(bytes) {
            crate::RaceControllerMessage::Unknown => None,
            message => Some(LinkEvent::Control(ControlMessage::RaceController(message))),
        });
    }
    decode(uuid, value, derived)
}

fn decode(
    characteristic: u128,
    value: &[u8],
    derived: &mut crate::cscs::CadenceSpeed,
) -> Result<Option<LinkEvent>, SourceError> {
    match characteristic {
        crate::uuids::HEART_RATE_MEASUREMENT => Ok(Some(LinkEvent::Reading(SensorReading::from(
            crate::hrs::decode(value)?,
        )))),
        crate::uuids::SPEED_CADENCE_MEASUREMENT => {
            let measurement = crate::cscs::decode(value)?;
            let (cadence, speed) = derived.observe(&measurement);
            if cadence.is_none() && speed.is_none() {
                return Ok(None);
            }
            Ok(Some(LinkEvent::Reading(SensorReading::SpeedCadence {
                cadence_rpm: cadence.map(whole_rpm),
                speed_kph: speed,
            })))
        }
        crate::uuids::CYCLING_POWER_MEASUREMENT => {
            let measurement = crate::cps::decode(value)?;
            // CPS crank and wheel counters are derived into cadence and speed
            // here, at the boundary, like CSC. The PWA only derived cadence; the
            // wheel counter is lossless and gives a speed when the meter sends
            // one, so it is not thrown away.
            let (cadence, speed) = derived.observe_cps(
                measurement
                    .cumulative_wheel_revolutions
                    .zip(measurement.last_wheel_event_time_s),
                measurement
                    .cumulative_crank_revolutions
                    .zip(measurement.last_crank_event_time_s),
            );
            Ok(Some(LinkEvent::Reading(SensorReading::Power {
                watts: i32::from(measurement.power_w),
                cadence_rpm: cadence.map(whole_rpm),
                speed_kph: speed,
            })))
        }
        crate::uuids::SMO2_SENSOR_DATA => Ok(Some(LinkEvent::Reading(SensorReading::from(
            crate::moxy::decode(value)?,
        )))),
        crate::uuids::CORE_BODY_TEMPERATURE => Ok(Some(LinkEvent::Reading(SensorReading::from(
            crate::core_temp::decode(value)?,
        )))),
        crate::uuids::OPEN_BIKE_CONTROL_BUTTON_STATE => {
            let messages = crate::open_bike_control::decode_frame(value);
            if messages.is_empty() {
                return Ok(None);
            }
            Ok(Some(LinkEvent::Control(ControlMessage::Buttons(messages))))
        }
        crate::uuids::RACE_CONTROLLER_MEASUREMENT => match crate::race_controller::decode(value) {
            crate::RaceControllerMessage::Unknown => Ok(None),
            message => Ok(Some(LinkEvent::Control(ControlMessage::RaceController(
                message,
            )))),
        },
        _ => Ok(None),
    }
}

/// Revolutions per minute arrive as a float; the wire type is whole rpm.
fn whole_rpm(rpm: f64) -> u32 {
    rpm.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

#[cfg(test)]
#[path = "sensor_radio_tests.rs"]
mod tests;
