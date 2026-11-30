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

use btleplug::api::{Central, Characteristic, Peripheral as _, ValueNotification};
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
        let (peripheral, name, measurement, notifications) = runtime.block_on(async {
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
            Ok((peripheral, name, measurement, notifications))
        })?;
        links.insert(
            id.to_owned(),
            SensorLink {
                name: name.clone(),
                peripheral,
                measurement,
                notifications,
                derived: crate::cscs::CadenceSpeed::default(),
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
                        if let Some(event) = decode(
                            link.measurement.uuid.as_u128(),
                            &notification.value,
                            &mut link.derived,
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
            Ok(Some(LinkEvent::Reading(SensorReading::Power {
                watts: i32::from(measurement.power_w),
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
mod tests {
    use super::*;

    #[test]
    fn a_heart_rate_notification_becomes_a_tagged_reading() {
        // flags 0x00, uint8 heart rate 81, as the HRS golden frame in hrs.
        let event = decode(
            crate::uuids::HEART_RATE_MEASUREMENT,
            &[0x00, 81],
            &mut Default::default(),
        )
        .expect("frame decodes")
        .expect("a heart rate frame yields a reading");
        assert_eq!(
            event,
            LinkEvent::Reading(SensorReading::HeartRate {
                bpm: 81,
                rr_interval_s: Vec::new(),
            })
        );
    }

    #[test]
    fn a_speed_cadence_notification_yields_cadence_and_speed() {
        let mut derived = crate::cscs::CadenceSpeed::default();
        let first = decode(
            crate::uuids::SPEED_CADENCE_MEASUREMENT,
            &[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            &mut derived,
        )
        .expect("frame decodes")
        .expect("a CSC frame yields a reading");
        assert_eq!(
            first,
            LinkEvent::Reading(SensorReading::SpeedCadence {
                cadence_rpm: Some(0),
                speed_kph: Some(0.0),
            })
        );
        let second = decode(
            crate::uuids::SPEED_CADENCE_MEASUREMENT,
            &[0x03, 40, 0, 0, 0, 0x00, 0x50, 10, 0, 0x00, 0x28],
            &mut derived,
        )
        .expect("frame decodes")
        .expect("a CSC frame yields a reading");
        assert_eq!(
            second,
            LinkEvent::Reading(SensorReading::SpeedCadence {
                cadence_rpm: Some(60),
                speed_kph: Some(30.31),
            })
        );
    }

    #[test]
    fn a_cadence_only_notification_reports_no_speed() {
        let mut derived = crate::cscs::CadenceSpeed::default();
        // Crank-only frames: 2 revolutions at 1 s, then 12 at 11 s, so 60 rpm.
        let first = decode(
            crate::uuids::SPEED_CADENCE_MEASUREMENT,
            &[0x02, 0x02, 0x00, 0x00, 0x04],
            &mut derived,
        )
        .expect("frame decodes")
        .expect("a cadence-only frame still yields a reading");
        assert_eq!(
            first,
            LinkEvent::Reading(SensorReading::SpeedCadence {
                cadence_rpm: Some(0),
                speed_kph: None,
            })
        );
        let second = decode(
            crate::uuids::SPEED_CADENCE_MEASUREMENT,
            &[0x02, 0x0C, 0x00, 0x00, 0x2C],
            &mut derived,
        )
        .expect("frame decodes")
        .expect("a cadence-only frame still yields a reading");
        assert_eq!(
            second,
            LinkEvent::Reading(SensorReading::SpeedCadence {
                cadence_rpm: Some(60),
                speed_kph: None,
            }),
            "a cadence-only sensor reports no speed"
        );
    }

    #[test]
    fn a_standalone_power_frame_becomes_a_power_reading() {
        // The CPS reference frame, 33 W; the trainer path uses the same decoder.
        let event = decode(
            crate::uuids::CYCLING_POWER_MEASUREMENT,
            &[
                0x30, 0x00, 0x21, 0x00, 0x2A, 0x00, 0x00, 0x00, 0xC4, 0x60, 0x12, 0x00, 0xF7, 0x04,
            ],
            &mut Default::default(),
        )
        .expect("frame decodes")
        .expect("a CPS frame yields a reading");
        assert_eq!(
            event,
            LinkEvent::Reading(SensorReading::Power { watts: 33 })
        );
    }

    #[test]
    fn a_moxy_frame_becomes_a_tagged_reading() {
        let event = decode(
            crate::uuids::SMO2_SENSOR_DATA,
            &[0xCB, 0x06, 0x15, 0x02, 0x16, 0x02, 0xC0, 0x04, 0x00],
            &mut Default::default(),
        )
        .expect("frame decodes")
        .expect("a Moxy frame yields a reading");
        assert_eq!(
            event,
            LinkEvent::Reading(SensorReading::SmO2 {
                sensor_count: 1739,
                current_percent: 53.3,
                previous_percent: 53.4,
                total_hemoglobin_gdl: 12.16,
            })
        );
    }

    #[test]
    fn a_core_temperature_frame_becomes_a_tagged_reading() {
        let event = decode(
            crate::uuids::CORE_BODY_TEMPERATURE,
            &[0x17, 0xE4, 0x0E, 0x07, 0x0F, 0x00, 0x00, 0x13, 0x82],
            &mut Default::default(),
        )
        .expect("frame decodes")
        .expect("a CORE frame yields a reading");
        assert_eq!(
            event,
            LinkEvent::Reading(SensorReading::CoreTemp {
                core_c: 38.12,
                skin_c: Some(38.47),
            })
        );
    }

    #[test]
    fn an_open_bike_control_frame_becomes_button_input() {
        let event = decode(
            crate::uuids::OPEN_BIKE_CONTROL_BUTTON_STATE,
            &[0x01, 0x01, 0x01],
            &mut Default::default(),
        )
        .expect("frame decodes")
        .expect("a button frame yields control input");
        let LinkEvent::Control(ControlMessage::Buttons(messages)) = event else {
            panic!("OBC yields button messages, not a metric");
        };
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].action, crate::ButtonAction::ShiftUp);
        assert_eq!(messages[0].state, crate::ButtonState::Pressed);
    }

    #[test]
    fn a_race_controller_button_frame_becomes_control_input() {
        let event = decode(
            crate::uuids::RACE_CONTROLLER_MEASUREMENT,
            &[0x07, 0x00, 0x00, 0x01, 0x01],
            &mut Default::default(),
        )
        .expect("frame decodes")
        .expect("a button frame yields control input");
        assert_eq!(
            event,
            LinkEvent::Control(ControlMessage::RaceController(
                crate::RaceControllerMessage::Buttons {
                    plus: true,
                    minus: false,
                }
            ))
        );
    }

    #[test]
    fn a_frame_on_a_characteristic_without_a_codec_yields_no_event() {
        assert_eq!(
            decode(
                crate::uuids::BATTERY_LEVEL,
                &[0x64],
                &mut Default::default()
            ),
            Ok(None)
        );
    }

    #[test]
    fn a_truncated_heart_rate_frame_is_a_protocol_error_not_a_sample() {
        assert!(matches!(
            decode(
                crate::uuids::HEART_RATE_MEASUREMENT,
                &[0x01],
                &mut Default::default()
            ),
            Err(SourceError::Protocol(_))
        ));
    }

    #[test]
    fn every_decodable_role_subscribes_to_its_characteristic() {
        for (role, characteristic) in [
            (
                DeviceRole::HeartRate,
                GattCharacteristic::HeartRateMeasurement,
            ),
            (
                DeviceRole::SpeedCadence,
                GattCharacteristic::SpeedCadenceMeasurement,
            ),
            (
                DeviceRole::PowerMeter,
                GattCharacteristic::CyclingPowerMeasurement,
            ),
            (DeviceRole::SmO2, GattCharacteristic::SmO2SensorData),
            (
                DeviceRole::CoreTemp,
                GattCharacteristic::CoreBodyTemperature,
            ),
            (
                DeviceRole::OpenBikeControl,
                GattCharacteristic::OpenBikeControlButtonState,
            ),
            (
                DeviceRole::RaceController,
                GattCharacteristic::RaceControllerMeasurement,
            ),
        ] {
            assert_eq!(measurement_characteristic(role), Some(characteristic));
        }
        assert_eq!(measurement_characteristic(DeviceRole::Generic), None);
        assert_eq!(measurement_characteristic(DeviceRole::Controllable), None);
    }

    #[test]
    fn a_role_without_a_codec_never_connects() {
        let mut radio = SensorRadio::new().expect("a runtime needs no adapter");
        let error = radio
            .connect("aa:bb", DeviceRole::Generic, Duration::from_millis(1))
            .expect_err("no codec for Generic");
        assert_eq!(error, SourceError::DeviceNotFound);
        assert!(!radio.is_connected("aa:bb"));
    }

    #[test]
    fn an_empty_radio_reports_a_closed_link_rather_than_hanging() {
        let mut radio = SensorRadio::new().expect("a runtime needs no adapter");
        assert_eq!(
            radio.poll_events(Duration::from_millis(1)),
            Err(SourceError::LinkClosed)
        );
        assert_eq!(radio.close("aa:bb"), Err(SourceError::DeviceNotFound));
        radio.close_all();
    }
}
