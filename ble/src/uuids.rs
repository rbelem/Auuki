//! The GATT identifiers this crate understands, as plain 128-bit numbers.
//!
//! Keeping them as `u128` means the pure model and the codecs need no BLE crate;
//! the radio feature maps `btleplug`'s `Uuid::as_u128()` onto these constants.

/// Base of every 16-bit Bluetooth SIG UUID: `0000xxxx-0000-1000-8000-00805f9b34fb`.
const SIG_BASE: u128 = 0x0000_0000_1000_8000_0080_5f9b_34fb;

pub const FTMS_SERVICE: u128 = sig(0x1826);
pub const CYCLING_POWER_SERVICE: u128 = sig(0x1818);
pub const HEART_RATE_SERVICE: u128 = sig(0x180d);
pub const SPEED_CADENCE_SERVICE: u128 = sig(0x1816);
pub const BATTERY_SERVICE: u128 = sig(0x180f);
pub const FEC_SERVICE: u128 = 0x6e40_fec1_b5a3_f393_e0a9_e50e_24dc_ca9e;
pub const WAHOO_FITNESS_MACHINE_SERVICE: u128 = 0xa026_ee0b_0a7d_4ab3_97fa_f150_0f9f_eb8b;

pub const INDOOR_BIKE_DATA: u128 = sig(0x2ad2);
pub const FITNESS_MACHINE_CONTROL_POINT: u128 = sig(0x2ad9);
pub const CYCLING_POWER_MEASUREMENT: u128 = sig(0x2a63);
pub const SPEED_CADENCE_MEASUREMENT: u128 = sig(0x2a5b);
pub const HEART_RATE_MEASUREMENT: u128 = sig(0x2a37);
pub const BATTERY_LEVEL: u128 = sig(0x2a19);
pub const FEC_DATA: u128 = 0x6e40_fec2_b5a3_f393_e0a9_e50e_24dc_ca9e;
pub const FEC_CONTROL: u128 = 0x6e40_fec3_b5a3_f393_e0a9_e50e_24dc_ca9e;
pub const WAHOO_TRAINER_CONTROL: u128 = 0xa026_e005_0a7d_4ab3_97fa_f150_0f9f_eb8b;

const fn sig(short: u16) -> u128 {
    ((short as u128) << 96) | SIG_BASE
}

/// A primary service the setup planner recognises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GattService {
    FitnessMachine,
    Fec,
    WahooFitnessMachine,
    CyclingPower,
    SpeedCadence,
    HeartRate,
    Battery,
}

impl GattService {
    pub const fn uuid(self) -> u128 {
        match self {
            GattService::FitnessMachine => FTMS_SERVICE,
            GattService::Fec => FEC_SERVICE,
            GattService::WahooFitnessMachine => WAHOO_FITNESS_MACHINE_SERVICE,
            GattService::CyclingPower => CYCLING_POWER_SERVICE,
            GattService::SpeedCadence => SPEED_CADENCE_SERVICE,
            GattService::HeartRate => HEART_RATE_SERVICE,
            GattService::Battery => BATTERY_SERVICE,
        }
    }

    pub fn from_uuid(uuid: u128) -> Option<Self> {
        [
            GattService::FitnessMachine,
            GattService::Fec,
            GattService::WahooFitnessMachine,
            GattService::CyclingPower,
            GattService::SpeedCadence,
            GattService::HeartRate,
            GattService::Battery,
        ]
        .into_iter()
        .find(|service| service.uuid() == uuid)
    }
}

/// A characteristic the radio subscribes to or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GattCharacteristic {
    IndoorBikeData,
    FitnessMachineControlPoint,
    CyclingPowerMeasurement,
    SpeedCadenceMeasurement,
    HeartRateMeasurement,
    BatteryLevel,
    FecData,
    FecControl,
    WahooTrainerControl,
}

impl GattCharacteristic {
    pub const fn uuid(self) -> u128 {
        match self {
            GattCharacteristic::IndoorBikeData => INDOOR_BIKE_DATA,
            GattCharacteristic::FitnessMachineControlPoint => FITNESS_MACHINE_CONTROL_POINT,
            GattCharacteristic::CyclingPowerMeasurement => CYCLING_POWER_MEASUREMENT,
            GattCharacteristic::SpeedCadenceMeasurement => SPEED_CADENCE_MEASUREMENT,
            GattCharacteristic::HeartRateMeasurement => HEART_RATE_MEASUREMENT,
            GattCharacteristic::BatteryLevel => BATTERY_LEVEL,
            GattCharacteristic::FecData => FEC_DATA,
            GattCharacteristic::FecControl => FEC_CONTROL,
            GattCharacteristic::WahooTrainerControl => WAHOO_TRAINER_CONTROL,
        }
    }

    pub fn from_uuid(uuid: u128) -> Option<Self> {
        [
            GattCharacteristic::IndoorBikeData,
            GattCharacteristic::FitnessMachineControlPoint,
            GattCharacteristic::CyclingPowerMeasurement,
            GattCharacteristic::SpeedCadenceMeasurement,
            GattCharacteristic::HeartRateMeasurement,
            GattCharacteristic::BatteryLevel,
            GattCharacteristic::FecData,
            GattCharacteristic::FecControl,
            GattCharacteristic::WahooTrainerControl,
        ]
        .into_iter()
        .find(|characteristic| characteristic.uuid() == uuid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sig_uuids_are_canonical() {
        assert_eq!(FTMS_SERVICE, 0x0000_1826_0000_1000_8000_0080_5f9b_34fb);
        assert_eq!(
            CYCLING_POWER_MEASUREMENT,
            0x0000_2a63_0000_1000_8000_0080_5f9b_34fb
        );
    }

    #[test]
    fn vendor_uuids_round_trip() {
        assert_eq!(
            GattService::from_uuid(0x6e40_fec1_b5a3_f393_e0a9_e50e_24dc_ca9e),
            Some(GattService::Fec)
        );
        assert_eq!(GattService::from_uuid(0x1234), None);
    }
}
