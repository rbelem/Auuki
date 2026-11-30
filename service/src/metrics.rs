//! Resolve one coherent ride sample from several live sensors.
//!
//! The old PWA picked a device per metric by priority (src/ble/enums.js): a power meter
//! outranks a trainer for power, a speed/cadence sensor outranks a power meter for cadence,
//! a heart-rate strap outranks a trainer for heart rate. Several links are live at once, so
//! the winner is chosen from what actually reported this tick, not from what is merely
//! connected. A sensor that stopped reporting does not keep a stale value alive.
//!
//! Pure by design: the radio thread hands in the values it decoded, this module decides which
//! one the view sees, and the service publishes the result.

use auuki_protocol::{DeviceRole, DeviceSlot, Metrics};

/// One 1 Hz report from one role link. A tagged union makes a recognised role
/// and a usable role different things: only a variant with a codec can be produced.
/// The trainer channel keeps emitting its own PowerSample and is projected into
/// the Trainer variant at the service boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum SensorReading {
    /// The trainer channel. It is the only link that owns control writes, and
    /// FTMS frames may carry power plus companion metrics in one report.
    Trainer {
        power_watts: Option<i32>,
        cadence_rpm: Option<u32>,
        speed_kph: Option<f64>,
        heart_rate_bpm: Option<u32>,
    },
    /// A heart-rate role link. RR intervals are an owned series, not a scalar.
    HeartRate { bpm: u32, rr_interval_s: Vec<f64> },
    /// A cycling speed and cadence role link.
    SpeedCadence { cadence_rpm: u32, speed_kph: f64 },
    /// A standalone power meter role link.
    Power { watts: i32 },
}
/// Highest-priority live role that reported a given metric, in PWA order.
const POWER_PRIORITY: [DeviceRole; 2] = [DeviceRole::PowerMeter, DeviceRole::Controllable];
const CADENCE_PRIORITY: [DeviceRole; 4] = [
    DeviceRole::SpeedCadence,
    DeviceRole::PowerMeter,
    DeviceRole::Controllable,
    DeviceRole::HeartRate,
];
const HEART_RATE_PRIORITY: [DeviceRole; 2] = [DeviceRole::HeartRate, DeviceRole::Controllable];
const SPEED_PRIORITY: [DeviceRole; 2] = [DeviceRole::SpeedCadence, DeviceRole::Controllable];

fn pick<T: Copy>(
    readings: &[SensorReading],
    order: &[DeviceRole],
    role_of: impl Fn(&SensorReading) -> Option<DeviceRole> + Copy,
    field: impl Fn(&SensorReading) -> Option<T> + Copy,
) -> Option<T> {
    order.iter().find_map(|wanted| {
        readings
            .iter()
            .filter(|reading| role_of(reading) == Some(*wanted))
            .find_map(field)
    })
}

fn reading_role(reading: &SensorReading) -> Option<DeviceRole> {
    match reading {
        SensorReading::Trainer { .. } => Some(DeviceRole::Controllable),
        SensorReading::HeartRate { .. } => Some(DeviceRole::HeartRate),
        SensorReading::SpeedCadence { .. } => Some(DeviceRole::SpeedCadence),
        SensorReading::Power { .. } => Some(DeviceRole::PowerMeter),
    }
}

pub fn resolve(readings: &[SensorReading]) -> Metrics {
    Metrics {
        power_watts: pick(readings, &POWER_PRIORITY, reading_role, |r| match r {
            SensorReading::Trainer { power_watts, .. } => *power_watts,
            SensorReading::Power { watts } => Some(*watts),
            _ => None,
        }),
        cadence_rpm: pick(readings, &CADENCE_PRIORITY, reading_role, |r| match r {
            SensorReading::Trainer { cadence_rpm, .. } => *cadence_rpm,
            SensorReading::SpeedCadence { cadence_rpm, .. } => Some(*cadence_rpm),
            _ => None,
        }),
        speed_kph: pick(readings, &SPEED_PRIORITY, reading_role, |r| match r {
            SensorReading::Trainer { speed_kph, .. } => *speed_kph,
            SensorReading::SpeedCadence { speed_kph, .. } => Some(*speed_kph),
            _ => None,
        }),
        heart_rate_bpm: pick(readings, &HEART_RATE_PRIORITY, reading_role, |r| match r {
            SensorReading::Trainer { heart_rate_bpm, .. } => *heart_rate_bpm,
            SensorReading::HeartRate { bpm, .. } => Some(*bpm),
            _ => None,
        }),
        ..Metrics::default()
    }
}
/// Update one role's slot, preserving the order slots were first seen in. A disconnect
/// removes the slot; a connect replaces the slot for the same role only when ids differ.
pub fn update_slot(slots: &mut Vec<DeviceSlot>, slot: DeviceSlot) {
    if let Some(existing) = slots.iter_mut().find(|s| s.role == slot.role) {
        *existing = slot;
    } else {
        slots.push(slot);
    }
}

pub fn remove_slot(slots: &mut Vec<DeviceSlot>, id: &str) {
    slots.retain(|slot| slot.id != id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trainer(hr: Option<u32>, watts: Option<i32>) -> SensorReading {
        SensorReading::Trainer {
            power_watts: watts,
            cadence_rpm: None,
            speed_kph: None,
            heart_rate_bpm: hr,
        }
    }

    fn strap(bpm: u32) -> SensorReading {
        SensorReading::HeartRate {
            bpm,
            rr_interval_s: Vec::new(),
        }
    }
    #[test]
    fn a_heart_rate_strap_beats_a_trainer_for_heart_rate() {
        let metrics = resolve(&[trainer(Some(160), Some(250)), strap(142)]);
        assert_eq!(metrics.heart_rate_bpm, Some(142));
        assert_eq!(metrics.power_watts, Some(250));
    }

    #[test]
    fn a_power_meter_beats_a_trainer_for_power() {
        let metrics = resolve(&[
            trainer(None, Some(250)),
            SensorReading::Power { watts: 248 },
        ]);
        assert_eq!(metrics.power_watts, Some(248));
    }

    #[test]
    fn a_silent_higher_priority_sensor_does_not_hide_a_live_one() {
        // A strap with no beats produces no reading, so the trainer's HR wins.
        let metrics = resolve(&[trainer(Some(151), Some(200))]);
        assert_eq!(metrics.heart_rate_bpm, Some(151));
    }

    #[test]
    fn cadence_comes_from_the_speed_sensor_before_the_trainer() {
        let speed = SensorReading::SpeedCadence {
            cadence_rpm: 88,
            speed_kph: 30.0,
        };
        let trainer = SensorReading::Trainer {
            power_watts: Some(200),
            cadence_rpm: Some(91),
            speed_kph: None,
            heart_rate_bpm: None,
        };
        let metrics = resolve(&[trainer, speed]);
        assert_eq!(metrics.cadence_rpm, Some(88));
    }

    #[test]
    fn an_empty_tick_clears_every_metric() {
        let metrics = resolve(&[]);
        assert_eq!(metrics.power_watts, None);
        assert_eq!(metrics.heart_rate_bpm, None);
        assert_eq!(metrics.cadence_rpm, None);
        assert_eq!(metrics.speed_kph, None);
    }

    #[test]
    fn slot_updates_replace_the_same_role_and_removals_target_one_id() {
        let mut slots = Vec::new();
        update_slot(
            &mut slots,
            DeviceSlot {
                id: "h10-a".into(),
                role: DeviceRole::HeartRate,
                status: auuki_protocol::DeviceStatus::Connecting,
                name: None,
            },
        );
        update_slot(
            &mut slots,
            DeviceSlot {
                id: "h10-b".into(),
                role: DeviceRole::HeartRate,
                status: auuki_protocol::DeviceStatus::Connected,
                name: Some("Polar H10".into()),
            },
        );
        assert_eq!(slots.len(), 1, "one live link per role");
        assert_eq!(slots[0].id, "h10-b");
        remove_slot(&mut slots, "h10-a");
        assert_eq!(slots.len(), 1, "a stale id must not drop the live link");
        remove_slot(&mut slots, "h10-b");
        assert!(slots.is_empty());
    }
    #[test]
    fn a_trainer_variant_keeps_companion_metrics_alongside_power() {
        let reading = SensorReading::Trainer {
            power_watts: Some(250),
            cadence_rpm: Some(91),
            speed_kph: Some(45.0),
            heart_rate_bpm: Some(160),
        };
        let metrics = resolve(&[reading]);
        assert_eq!(metrics.power_watts, Some(250));
        assert_eq!(metrics.cadence_rpm, Some(91));
        assert_eq!(metrics.speed_kph, Some(45.0));
        assert_eq!(metrics.heart_rate_bpm, Some(160));
    }
    #[test]
    fn a_tagged_heart_rate_reading_projects_into_metrics() {
        // A heart-rate reading is tagged with its role; projection yields only beats.
        let reading = SensorReading::HeartRate {
            bpm: 142,
            rr_interval_s: Vec::new(),
        };
        let metrics = resolve(&[reading]);
        assert_eq!(metrics.heart_rate_bpm, Some(142));
        assert_eq!(
            metrics.power_watts, None,
            "a strap remains a role, not a power source"
        );
    }
}
