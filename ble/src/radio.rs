//! The real radio, behind the `radio` feature.
//!
//! btleplug is async and the service is thread-per-role, so this type owns a
//! current-thread runtime and exposes the blocking [`PowerSource`] interface. The
//! runtime is declared last so it outlives the notification stream on drop.
//!
//! This file is type-checked in CI only with `--features radio`, and it has no
//! test that runs without a BLE adapter and a trainer. What it does not do yet:
//! wait for the FTMS 0x80 response before the next control write, and recover a
//! link that drops while scanning. Both are shell policy in the JS reference too.

use std::time::{Duration, Instant};

use btleplug::api::{Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, ValueNotification, WriteType};
use btleplug::platform::{Manager, Peripheral};
use futures::stream::Stream;
use futures::StreamExt;
use std::pin::Pin;
use uuid::Uuid;

use crate::device::LinkError;
use crate::fec::frame::{decode as decode_fec, FecMessage};
use crate::profile::{plan_services, ControlService, ServiceProfile, SetupPlan};
use crate::source::{PowerSample, PowerSampler, PowerSource, SourceError, TrainerControl};
use crate::target::{encode_target, request_control, TrainerTarget};
use crate::uuids::{GattCharacteristic, GattService};
use crate::{cps, ftms};

/// How a scan is narrowed. Give a name; with no name the first peripheral that
/// advertises a trainer service wins, which is rarely what a shared gym needs.
#[derive(Clone, Debug)]
pub struct RadioOptions {
    pub name_contains: Option<String>,
    pub scan_timeout: Duration,
}

impl Default for RadioOptions {
    fn default() -> Self {
        Self {
            name_contains: None,
            scan_timeout: Duration::from_secs(10),
        }
    }
}

/// A connected trainer.
pub struct BtleplugTrainer {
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
    /// Scan, connect, discover, subscribe, and ask for control.
    pub fn connect(options: &RadioOptions) -> Result<(Self, Connection), SourceError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| SourceError::Transport(error.to_string()))?;

        let found = runtime.block_on(scan(options))?;
        let peripheral = found;

        runtime.block_on(async {
            peripheral
                .connect()
                .await
                .map_err(|error| SourceError::Transport(error.to_string()))?;
            peripheral
                .discover_services()
                .await
                .map_err(|error| SourceError::Transport(error.to_string()))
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
            runtime.block_on(async { let _ = peripheral.disconnect().await; });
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
                .map_err(|error| SourceError::Transport(error.to_string()))?;
            peripheral
                .notifications()
                .await
                .map_err(|error| SourceError::Transport(error.to_string()))
        })?;

        if let (Some(control), Some(control_service)) = (control.as_ref(), plan.control) {
            let request = request_control(control_service);
            if !request.is_empty() {
                runtime
                    .block_on(peripheral.write(control, &request, WriteType::WithResponse))
                    .map_err(|error| SourceError::Transport(error.to_string()))?;
            }
        }

        Ok((
            Self {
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

    /// Disconnect and let the trainer go. Call after [`TrainerControl::reset`] and
    /// after the service's stop effects, matching the machine's shutdown order.
    pub fn close(&mut self) -> Result<(), SourceError> {
        self.runtime
            .block_on(self.peripheral.disconnect())
            .map_err(|error| SourceError::Transport(error.to_string()))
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
                }),
                FecMessage::CommandStatus(_) => None,
            });
        }
        if Some(uuid) == self.cycling_power {
            return Ok(Some(
                cps::decode(&notification.value)?.power_sample(),
            ));
        }
        Ok(None)
    }
}

impl PowerSource for BtleplugTrainer {
    fn next_sample(&mut self) -> Result<Option<PowerSample>, SourceError> {
        loop {
            let notification = self.runtime.block_on(self.notifications.next());
            let Some(notification) = notification else {
                return Ok(None);
            };
            let Some(sample) = self.decode(&notification)? else {
                continue;
            };
            self.sampler.observe(sample);
            if let Some(due) = self.sampler.emit(Instant::now()) {
                return Ok(Some(due));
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
            .block_on(self.peripheral.write(&control, &bytes, WriteType::WithResponse))
            .map_err(|error| SourceError::Transport(error.to_string()))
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
                .map_err(|error| SourceError::Transport(error.to_string()))?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(())
        })
    }
}

async fn scan(options: &RadioOptions) -> Result<Peripheral, SourceError> {
    let manager = Manager::new()
        .await
        .map_err(|error| SourceError::Transport(error.to_string()))?;
    let adapter = manager
        .adapters()
        .await
        .map_err(|error| SourceError::Transport(error.to_string()))?
        .into_iter()
        .next()
        .ok_or(SourceError::Transport("no Bluetooth adapter".to_string()))?;

    adapter
        .start_scan(ScanFilter {
            services: vec![
                Uuid::from_u128(crate::uuids::FTMS_SERVICE),
                Uuid::from_u128(crate::uuids::FEC_SERVICE),
                Uuid::from_u128(crate::uuids::WAHOO_FITNESS_MACHINE_SERVICE),
                Uuid::from_u128(crate::uuids::CYCLING_POWER_SERVICE),
            ],
        })
        .await
        .map_err(|error| SourceError::Transport(error.to_string()))?;

    let deadline = Instant::now() + options.scan_timeout;
    let found = loop {
        let peripherals = adapter
            .peripherals()
            .await
            .map_err(|error| SourceError::Transport(error.to_string()))?;
        let mut match_by_name = None;
        let mut first = None;
        for peripheral in peripherals {
            let properties = peripheral
                .properties()
                .await
                .map_err(|error| SourceError::Transport(error.to_string()))?;
            let name = properties.and_then(|properties| properties.local_name);
            if first.is_none() {
                first = Some(peripheral.clone());
            }
            if let (Some(wanted), Some(name)) = (options.name_contains.as_deref(), name.as_deref()) {
                if name.to_lowercase().contains(&wanted.to_lowercase()) {
                    match_by_name = Some(peripheral);
                    break;
                }
            }
        }
        let candidate = if options.name_contains.is_none() {
            match_by_name.or(first)
        } else {
            match_by_name
        };
        if let Some(found) = candidate {
            break found;
        }
        if Instant::now() >= deadline {
            let _ = adapter.stop_scan().await;
            return Err(SourceError::DeviceNotFound);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    adapter
        .stop_scan()
        .await
        .map_err(|error| SourceError::Transport(error.to_string()))?;
    Ok(found)
}

/// The link error a failed connect reports to the machine.
pub fn link_error(error: &SourceError) -> LinkError {
    match error {
        SourceError::DeviceNotFound => LinkError::NoSupportedService,
        SourceError::Transport(message) if message.contains("adapter") => LinkError::AdapterUnavailable,
        SourceError::Transport(_) | SourceError::Protocol(_) | SourceError::LinkClosed
        | SourceError::UnsupportedTarget => LinkError::Refused,
    }
}
