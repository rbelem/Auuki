//! The real radio, behind the `radio` feature.
//!
//! btleplug is async and the service is thread-per-role, so a connection owns a
//! current-thread runtime and exposes the blocking power interface the service
//! pumps. The runtime is declared last so it outlives the notification stream on
//! drop.
//!
//! Shape: [`TrainerRadio`] is the adapter, and it is stateless. `scan` reports what
//! the adapter sees; `connect` finds one of those ids, discovers its services, and
//! hands back a connected [`BtleplugTrainer`]. Selection by id, not by name, is what
//! a device chooser needs and what an automatic reconnect can repeat.
//!
//! This file is type-checked only with `--features radio`, and it has no test that
//! runs without a BLE adapter and a trainer. What it does not do yet: wait for the
//! FTMS 0x80 response before the next control write.

use std::pin::Pin;
use std::time::{Duration, Instant};

use btleplug::api::{
    Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, ValueNotification,
    WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::stream::Stream;
use futures::StreamExt;
use uuid::Uuid;

use crate::fec::frame::{decode as decode_fec, FecMessage};
use crate::profile::{plan_services, ControlService, ServiceProfile, SetupPlan};
use crate::source::{
    DeviceInfo, LinkError, PowerSample, PowerSampler, PowerSource, SourceError, TrainerControl,
};
use crate::target::{encode_target, request_control, TrainerTarget};
use crate::uuids::{GattCharacteristic, GattService};
use crate::{cps, ftms};

/// How long one blocking read waits for a notification before the link counts as
/// quiet rather than gone.
const QUIET_POLL: Duration = Duration::from_secs(30);

/// What a trainer scan accepts: FTMS, FEC, Wahoo's fitness machine, cycling power.
pub(crate) const TRAINER_SCAN_SERVICES: [u128; 4] = [
    crate::uuids::FTMS_SERVICE,
    crate::uuids::FEC_SERVICE,
    crate::uuids::WAHOO_FITNESS_MACHINE_SERVICE,
    crate::uuids::CYCLING_POWER_SERVICE,
];

/// Every service the PWA's webBle.filters.all() accepts, sensors included.
pub(crate) const SENSOR_SCAN_SERVICES: [u128; 10] = [
    crate::uuids::FTMS_SERVICE,
    crate::uuids::FEC_SERVICE,
    crate::uuids::WAHOO_FITNESS_MACHINE_SERVICE,
    crate::uuids::CYCLING_POWER_SERVICE,
    crate::uuids::SPEED_CADENCE_SERVICE,
    crate::uuids::HEART_RATE_SERVICE,
    crate::uuids::SMO2_SERVICE,
    crate::uuids::CORE_TEMP_SERVICE,
    crate::uuids::RACE_CONTROLLER_SERVICE,
    crate::uuids::OPEN_BIKE_CONTROL_SERVICE,
];

/// The adapter, as the service drives it: ask what is there, connect to one id.
pub struct TrainerRadio;

impl TrainerRadio {
    /// Every peripheral advertising a trainer or power service, bounded by
    /// `timeout`. Blocking: the scan runs for the whole timeout so the list is as
    /// complete as the adapter allows.
    pub fn scan(timeout: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        Self::scan_services(timeout, &TRAINER_SCAN_SERVICES)
    }

    /// Every peripheral with any role this crate can decode, trainers included.
    /// The device chooser uses this; the trainer auto-connect keeps the narrower
    /// filter so it cannot pick a heart-rate strap as the trainer.
    pub fn scan_all(timeout: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        Self::scan_services(timeout, &SENSOR_SCAN_SERVICES)
    }

    fn scan_services(timeout: Duration, services: &[u128]) -> Result<Vec<DeviceInfo>, SourceError> {
        let runtime = runtime()?;
        runtime.block_on(async {
            let adapter = adapter().await?;
            let found = discover(&adapter, None, services, timeout).await;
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

    /// Connect to `id` (as returned by [`TrainerRadio::scan`]), discover services,
    /// subscribe to the measurement stream, and ask for control. Returns as soon as
    /// the adapter lists that id; `timeout` bounds the wait for it.
    pub fn connect(
        id: &str,
        timeout: Duration,
    ) -> Result<(BtleplugTrainer, Connection), SourceError> {
        let runtime = runtime()?;
        let (peripheral, name) = runtime.block_on(async {
            let adapter = adapter().await?;
            let found = discover(&adapter, Some(id), &TRAINER_SCAN_SERVICES, timeout).await;
            let _ = adapter.stop_scan().await;
            match found?.into_iter().find(|(found, _)| found == id) {
                Some((_, peripheral)) => {
                    let name = local_name(&peripheral)
                        .await
                        .unwrap_or_else(|| id.to_owned());
                    Ok((peripheral, name))
                }
                None => Err(SourceError::DeviceNotFound),
            }
        })?;
        attach(runtime, peripheral, name)
    }
}

/// A connected trainer.
pub struct BtleplugTrainer {
    name: String,
    notifications: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
    peripheral: Peripheral,
    control: Option<Characteristic>,
    control_service: Option<ControlService>,
    indoor_bike_data: Option<Uuid>,
    fec_data: Option<Uuid>,
    cycling_power: Option<Uuid>,
    sampler: PowerSampler,
    runtime: tokio::runtime::Runtime,
}

/// What setup found and started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection {
    pub profile: ServiceProfile,
    pub plan: SetupPlan,
}

impl BtleplugTrainer {
    /// The name the device advertised, or its id when it advertised none.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The next 1 Hz sample, waiting at most `wait` for a notification.
    ///
    /// `Ok(None)` is a quiet but live link: the trainer is not notifying, which is
    /// what a rider coasting looks like. `Err(LinkClosed)` means the stream ended.
    pub fn next_sample_within(
        &mut self,
        wait: Duration,
    ) -> Result<Option<PowerSample>, SourceError> {
        let deadline = Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let next = self.runtime.block_on(async {
                tokio::time::timeout(remaining, self.notifications.next()).await
            });
            match next {
                Err(_elapsed) => return Ok(None),
                Ok(None) => return Err(SourceError::LinkClosed),
                Ok(Some(notification)) => {
                    if let Some(sample) = self.decode(&notification)? {
                        self.sampler.observe(sample);
                        if let Some(due) = self.sampler.emit(Instant::now()) {
                            return Ok(Some(due));
                        }
                    }
                }
            }
        }
    }

    /// Disconnect and let the trainer go. Call after [`TrainerControl::reset`] and
    /// after the service stop effects, matching the machine shutdown order.
    pub fn close(&mut self) -> Result<(), SourceError> {
        self.runtime
            .block_on(self.peripheral.disconnect())
            .map_err(transport)
    }

    fn decode(&self, notification: &ValueNotification) -> Result<Option<PowerSample>, SourceError> {
        let uuid = notification.uuid;
        if Some(uuid) == self.indoor_bike_data {
            return Ok(ftms::indoor_bike_data::decode(&notification.value)?.power_sample());
        }
        if Some(uuid) == self.fec_data {
            return Ok(match decode_fec(&notification.value)? {
                FecMessage::TrainerData(data) => Some(PowerSample {
                    watts: data.power_w as i16,
                    cadence_rpm: Some(f64::from(data.cadence_rpm)),
                    speed_kph: None,
                    heart_rate_bpm: None,
                }),
                FecMessage::CommandStatus(_) => None,
            });
        }
        if Some(uuid) == self.cycling_power {
            return Ok(Some(cps::decode(&notification.value)?.power_sample()));
        }
        Ok(None)
    }
}

impl PowerSource for BtleplugTrainer {
    fn next_sample(&mut self) -> Result<Option<PowerSample>, SourceError> {
        loop {
            if let Some(sample) = self.next_sample_within(QUIET_POLL)? {
                return Ok(Some(sample));
            }
        }
    }
}

impl TrainerControl for BtleplugTrainer {
    fn set_target(&mut self, target: TrainerTarget) -> Result<(), SourceError> {
        let control_service = self.control_service.ok_or(SourceError::UnsupportedTarget)?;
        let control = self.control.clone().ok_or(SourceError::UnsupportedTarget)?;
        let bytes = encode_target(control_service, target)?;
        self.runtime
            .block_on(
                self.peripheral
                    .write(&control, &bytes, WriteType::WithResponse),
            )
            .map_err(transport)
    }

    fn reset(&mut self) -> Result<(), SourceError> {
        if self.control_service != Some(ControlService::Ftms) {
            return Ok(());
        }
        let Some(control) = self.control.clone() else {
            return Ok(());
        };
        // 6ee9082 waits a second so the trainer can answer 0x80 before the link goes.
        self.runtime.block_on(async {
            self.peripheral
                .write(&control, &[0x01], WriteType::WithResponse)
                .await
                .map_err(transport)?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(())
        })
    }
}

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime, SourceError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(transport)
}

pub(crate) async fn adapter() -> Result<Adapter, SourceError> {
    Manager::new()
        .await
        .map_err(transport)?
        .adapters()
        .await
        .map_err(transport)?
        .into_iter()
        .next()
        .ok_or_else(|| SourceError::Transport("no Bluetooth adapter".to_string()))
}

/// The services a peripheral advertised, as a profile. Advertisement data only:
/// no connection, no service discovery.
pub(crate) async fn advertised_profile(peripheral: &Peripheral) -> ServiceProfile {
    let services = peripheral
        .properties()
        .await
        .ok()
        .flatten()
        .map(|properties| properties.services)
        .unwrap_or_default();
    ServiceProfile::from_services(
        services
            .iter()
            .filter_map(|uuid| GattService::from_uuid(uuid.as_u128())),
    )
}

pub(crate) async fn local_name(peripheral: &Peripheral) -> Option<String> {
    peripheral
        .properties()
        .await
        .ok()
        .flatten()
        .and_then(|properties| properties.local_name)
}

/// Poll the adapter until `wanted` is listed, or until `timeout` ends.
///
/// With `wanted = None` it keeps scanning for the whole timeout and returns
/// everything the adapter knows, which is what a chooser wants. With a wanted id it
/// returns as soon as that id appears, which is what a reconnect wants. `services`
/// is the scan filter: trainers take TRAINER_SCAN_SERVICES, sensors
/// SENSOR_SCAN_SERVICES.
pub(crate) async fn discover(
    adapter: &Adapter,
    wanted: Option<&str>,
    services: &[u128],
    timeout: Duration,
) -> Result<Vec<(String, Peripheral)>, SourceError> {
    adapter
        .start_scan(ScanFilter {
            services: services.iter().copied().map(Uuid::from_u128).collect(),
        })
        .await
        .map_err(transport)?;

    let deadline = Instant::now() + timeout;
    loop {
        let peripherals = adapter.peripherals().await.map_err(transport)?;
        let found: Vec<(String, Peripheral)> = peripherals
            .into_iter()
            .map(|peripheral| (peripheral.id().to_string(), peripheral))
            .collect();
        let reached = match wanted {
            Some(id) => found.iter().any(|(found, _)| found == id),
            None => false,
        };
        if reached || Instant::now() >= deadline {
            return Ok(found);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Finish the connection from an already-found peripheral: connect, discover,
/// subscribe, request control.
fn attach(
    runtime: tokio::runtime::Runtime,
    peripheral: Peripheral,
    name: String,
) -> Result<(BtleplugTrainer, Connection), SourceError> {
    runtime.block_on(async {
        peripheral.connect().await.map_err(transport)?;
        peripheral.discover_services().await.map_err(transport)
    })?;

    let profile = ServiceProfile::from_services(
        peripheral
            .services()
            .iter()
            .filter_map(|service| GattService::from_uuid(service.uuid.as_u128())),
    );
    let plan = plan_services(&profile);

    let characteristics: Vec<Characteristic> = peripheral.characteristics().into_iter().collect();
    let find = |wanted: GattCharacteristic| {
        characteristics
            .iter()
            .find(|characteristic| characteristic.uuid.as_u128() == wanted.uuid())
            .cloned()
    };

    let measurement = match plan.control {
        Some(ControlService::Ftms) => find(GattCharacteristic::IndoorBikeData),
        Some(ControlService::Fec) => find(GattCharacteristic::FecData),
        Some(ControlService::Wcps) => find(GattCharacteristic::CyclingPowerMeasurement),
        None => find(GattCharacteristic::CyclingPowerMeasurement),
    };
    let Some(measurement) = measurement else {
        runtime.block_on(async {
            let _ = peripheral.disconnect().await;
        });
        return Err(SourceError::DeviceNotFound);
    };

    let control = match plan.control {
        Some(ControlService::Ftms) => find(GattCharacteristic::FitnessMachineControlPoint),
        Some(ControlService::Fec) => find(GattCharacteristic::FecControl),
        Some(ControlService::Wcps) => find(GattCharacteristic::WahooTrainerControl),
        None => None,
    };

    let notifications = runtime.block_on(async {
        peripheral
            .subscribe(&measurement)
            .await
            .map_err(transport)?;
        peripheral.notifications().await.map_err(transport)
    })?;

    if let (Some(control), Some(control_service)) = (control.as_ref(), plan.control) {
        let request = request_control(control_service);
        if !request.is_empty() {
            runtime
                .block_on(peripheral.write(control, &request, WriteType::WithResponse))
                .map_err(transport)?;
        }
    }

    Ok((
        BtleplugTrainer {
            name,
            notifications,
            peripheral,
            control,
            control_service: plan.control,
            indoor_bike_data: find(GattCharacteristic::IndoorBikeData).map(|c| c.uuid),
            fec_data: find(GattCharacteristic::FecData).map(|c| c.uuid),
            cycling_power: find(GattCharacteristic::CyclingPowerMeasurement).map(|c| c.uuid),
            sampler: PowerSampler::default(),
            runtime,
        },
        Connection { profile, plan },
    ))
}

pub(crate) fn transport(error: impl std::fmt::Display) -> SourceError {
    SourceError::Transport(error.to_string())
}

/// The link error a failed connect reports to the machine.
pub fn link_error(error: &SourceError) -> LinkError {
    match error {
        SourceError::DeviceNotFound => LinkError::NoSupportedService,
        SourceError::Transport(message) if message.contains("adapter") => {
            LinkError::AdapterUnavailable
        }
        SourceError::Transport(_)
        | SourceError::Protocol(_)
        | SourceError::LinkClosed
        | SourceError::UnsupportedTarget => LinkError::Refused,
    }
}
