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
/// Moxy muscle oxygen, from the PWA's `uuids.smo2`.
pub const SMO2_SERVICE: u128 = 0x6404_d801_4cb9_11e8_b566_0800_200c_9a66;
/// CORE body temperature (greenTEG), from the PWA's `uuids.coreTemp`.
pub const CORE_TEMP_SERVICE: u128 = 0x0000_2100_5b1e_4347_b07c_97b5_14da_e121;
/// Zwift Click / Play buttons, from the PWA's `uuids.openBikeControl`.
pub const OPEN_BIKE_CONTROL_SERVICE: u128 = 0xd273_f680_d548_419d_b9d1_fa04_7234_5229;
/// Zwift race controller, from the PWA's `uuids.raceController`.
pub const RACE_CONTROLLER_SERVICE: u128 = 0x0000_0001_19ca_4651_86e5_fa29_dcdd_09d1;

pub const INDOOR_BIKE_DATA: u128 = sig(0x2ad2);
pub const FITNESS_MACHINE_CONTROL_POINT: u128 = sig(0x2ad9);
pub const CYCLING_POWER_MEASUREMENT: u128 = sig(0x2a63);
pub const SPEED_CADENCE_MEASUREMENT: u128 = sig(0x2a5b);
pub const HEART_RATE_MEASUREMENT: u128 = sig(0x2a37);
pub const BATTERY_LEVEL: u128 = sig(0x2a19);
pub const FEC_DATA: u128 = 0x6e40_fec2_b5a3_f393_e0a9_e50e_24dc_ca9e;
pub const FEC_CONTROL: u128 = 0x6e40_fec3_b5a3_f393_e0a9_e50e_24dc_ca9e;
pub const WAHOO_TRAINER_CONTROL: u128 = 0xa026_e005_0a7d_4ab3_97fa_f150_0f9f_eb8b;
pub const SMO2_SENSOR_DATA: u128 = 0x6404_d804_4cb9_11e8_b566_0800_200c_9a66;
pub const CORE_BODY_TEMPERATURE: u128 = 0x0000_2101_5b1e_4347_b07c_97b5_14da_e121;
pub const OPEN_BIKE_CONTROL_BUTTON_STATE: u128 = 0xd273_f681_d548_419d_b9d1_fa04_7234_5229;
pub const RACE_CONTROLLER_MEASUREMENT: u128 = 0x0000_0002_19ca_4651_86e5_fa29_dcdd_09d1;
/// Handshake writes and encrypted commands.
pub const RACE_CONTROLLER_CONTROL_POINT: u128 = 0x0000_0003_19ca_4651_86e5_fa29_dcdd_09d1;
/// The device's public-key indication.
pub const RACE_CONTROLLER_RESPONSE: u128 = 0x0000_0004_19ca_4651_86e5_fa29_dcdd_09d1;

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
    SmO2,
    CoreTemp,
    OpenBikeControl,
    RaceController,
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
            GattService::SmO2 => SMO2_SERVICE,
            GattService::CoreTemp => CORE_TEMP_SERVICE,
            GattService::OpenBikeControl => OPEN_BIKE_CONTROL_SERVICE,
            GattService::RaceController => RACE_CONTROLLER_SERVICE,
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
            GattService::SmO2,
            GattService::CoreTemp,
            GattService::OpenBikeControl,
            GattService::RaceController,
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
    SmO2SensorData,
    CoreBodyTemperature,
    OpenBikeControlButtonState,
    RaceControllerMeasurement,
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
            GattCharacteristic::SmO2SensorData => SMO2_SENSOR_DATA,
            GattCharacteristic::CoreBodyTemperature => CORE_BODY_TEMPERATURE,
            GattCharacteristic::OpenBikeControlButtonState => OPEN_BIKE_CONTROL_BUTTON_STATE,
            GattCharacteristic::RaceControllerMeasurement => RACE_CONTROLLER_MEASUREMENT,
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
            GattCharacteristic::SmO2SensorData,
            GattCharacteristic::CoreBodyTemperature,
            GattCharacteristic::OpenBikeControlButtonState,
            GattCharacteristic::RaceControllerMeasurement,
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
