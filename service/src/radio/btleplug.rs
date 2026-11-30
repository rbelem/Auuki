//! The platform radio: btleplug behind the `Radio` seam.
//!
//! Compiled only with the `radio` feature, which pulls the Bluetooth stack at build
//! time (on Linux: pkg-config and the libdbus-1 development files).

use std::time::Duration;

use auuki_ble::radio::{BtleplugTrainer, TrainerRadio};
use auuki_ble::{
    DeviceInfo as BleDeviceInfo, DeviceRole as BleRole, PowerSample, SourceError, TrainerControl,
};

use super::sensor::SensorLink;
use super::{Disconnect, Radio};
use crate::rpc::{DeviceInfo, DeviceRole};

/// How long a connect waits for the adapter to list the chosen id. A device the
/// adapter already knows appears on the first poll.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The platform radio. Holds at most one link, because the service drives at most
/// one trainer.
#[derive(Default)]
pub struct BtleplugRadio {
    trainer: Option<BtleplugTrainer>,
}

impl Radio for BtleplugRadio {
    fn scan(&mut self, timeout: Duration) -> Result<Vec<DeviceInfo>, SourceError> {
        Ok(TrainerRadio::scan(timeout)?
            .into_iter()
            .map(from_ble)
            .collect())
    }

    fn connect(&mut self, id: &str) -> Result<String, SourceError> {
        // A second connect while one is live would leak the first link.
        if let Some(mut trainer) = self.trainer.take() {
            let _ = trainer.reset();
            let _ = trainer.close();
        }
        let (trainer, _connection) = TrainerRadio::connect(id, CONNECT_TIMEOUT)?;
        let name = trainer.name().to_owned();
        self.trainer = Some(trainer);
        Ok(name)
    }

    fn poll_sample(&mut self, wait: Duration) -> Result<Option<PowerSample>, SourceError> {
        let trainer = self.trainer.as_mut().ok_or(SourceError::LinkClosed)?;
        trainer.next_sample_within(wait)
    }

    fn close(&mut self, reason: Disconnect) {
        let Some(mut trainer) = self.trainer.take() else {
            return;
        };
        if reason == Disconnect::Intentional {
            // The machine resets FTMS trainers before the link goes (6ee9082).
            if let Err(error) = trainer.reset() {
                eprintln!("radio: reset failed: {error}");
            }
        }
        if let Err(error) = trainer.close() {
            eprintln!("radio: close failed: {error}");
        }
    }
}

/// The platform role-link radio: `SensorRadio` behind the service's seam. One
/// instance holds one link, because the sensor thread builds one per role.
pub struct PlatformSensors(auuki_ble::SensorRadio);

impl SensorLink for PlatformSensors {
    fn connect(
        &mut self,
        id: &str,
        role: DeviceRole,
        timeout: Duration,
    ) -> Result<String, SourceError> {
        self.0.connect(id, role_to_ble(role), timeout)
    }

    fn poll_samples(&mut self, wait: Duration) -> Result<Vec<PowerSample>, SourceError> {
        self.0.poll_samples(wait)
    }

    fn close(&mut self, id: &str) {
        if let Err(error) = self.0.close(id) {
            eprintln!("radio: close {id} failed: {error}");
        }
    }
}

/// Build one fresh role-link radio for the sensor thread.
pub fn platform_sensor() -> Result<Box<dyn SensorLink>, SourceError> {
    Ok(Box::new(PlatformSensors(auuki_ble::SensorRadio::new()?)))
}

/// The wire type is the service boundary type; the adapter own type lives with the
/// transport so `auuki-ble` keeps no dependency on the protocol crate.
fn from_ble(device: BleDeviceInfo) -> DeviceInfo {
    DeviceInfo {
        id: device.id,
        name: device.name,
        role: role_from_ble(device.role),
    }
}

/// The two crates name the same roles. An explicit match keeps a new role a compile
/// error here instead of a silently wrong number on the wire.
fn role_from_ble(role: BleRole) -> DeviceRole {
    match role {
        BleRole::Controllable => DeviceRole::Controllable,
        BleRole::SpeedCadence => DeviceRole::SpeedCadence,
        BleRole::PowerMeter => DeviceRole::PowerMeter,
        BleRole::HeartRate => DeviceRole::HeartRate,
        BleRole::SmO2 => DeviceRole::SmO2,
        BleRole::CoreTemp => DeviceRole::CoreTemp,
        BleRole::OpenBikeControl => DeviceRole::OpenBikeControl,
        BleRole::RaceController => DeviceRole::RaceController,
        BleRole::Generic => DeviceRole::Generic,
    }
}

fn role_to_ble(role: DeviceRole) -> BleRole {
    match role {
        DeviceRole::Controllable => BleRole::Controllable,
        DeviceRole::SpeedCadence => BleRole::SpeedCadence,
        DeviceRole::PowerMeter => BleRole::PowerMeter,
        DeviceRole::HeartRate => BleRole::HeartRate,
        DeviceRole::SmO2 => BleRole::SmO2,
        DeviceRole::CoreTemp => BleRole::CoreTemp,
        DeviceRole::OpenBikeControl => BleRole::OpenBikeControl,
        DeviceRole::RaceController => BleRole::RaceController,
        DeviceRole::Generic => BleRole::Generic,
    }
}
