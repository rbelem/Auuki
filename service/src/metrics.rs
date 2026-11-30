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

/// One 1 Hz report from one sensor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SensorReading {
    pub role: DeviceRole,
    pub power_watts: Option<i32>,
    pub cadence_rpm: Option<u32>,
    pub speed_kph: Option<f64>,
    pub heart_rate_bpm: Option<u32>,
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
    field: impl Fn(&SensorReading) -> Option<T> + Copy,
) -> Option<T> {
    order.iter().find_map(|role| {
        readings
            .iter()
            .filter(|reading| reading.role == *role)
            .find_map(field)
    })
}

/// Merge this tick's readings into one sample, keeping values from the highest-priority
/// sensor that reported each metric. elapsed_s belongs to the service clock and is filled
/// by the caller.
pub fn resolve(readings: &[SensorReading]) -> Metrics {
    Metrics {
        power_watts: pick(readings, &POWER_PRIORITY, |r| r.power_watts),
        cadence_rpm: pick(readings, &CADENCE_PRIORITY, |r| r.cadence_rpm),
        speed_kph: pick(readings, &SPEED_PRIORITY, |r| r.speed_kph),
        heart_rate_bpm: pick(readings, &HEART_RATE_PRIORITY, |r| r.heart_rate_bpm),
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

    fn reading(role: DeviceRole, hr: Option<u32>, watts: Option<i32>) -> SensorReading {
        SensorReading {
            role,
            power_watts: watts,
            heart_rate_bpm: hr,
            ..SensorReading::default()
        }
    }

    #[test]
    fn a_heart_rate_strap_beats_a_trainer_for_heart_rate() {
        let metrics = resolve(&[
            reading(DeviceRole::Controllable, Some(160), Some(250)),
            reading(DeviceRole::HeartRate, Some(142), None),
        ]);
        assert_eq!(metrics.heart_rate_bpm, Some(142));
        assert_eq!(metrics.power_watts, Some(250));
    }

    #[test]
    fn a_power_meter_beats_a_trainer_for_power() {
        let metrics = resolve(&[
            reading(DeviceRole::Controllable, None, Some(250)),
            reading(DeviceRole::PowerMeter, None, Some(248)),
        ]);
        assert_eq!(metrics.power_watts, Some(248));
    }

    #[test]
    fn a_silent_higher_priority_sensor_does_not_hide_a_live_one() {
        let metrics = resolve(&[
            reading(DeviceRole::HeartRate, None, None),
            reading(DeviceRole::Controllable, Some(151), Some(200)),
        ]);
        assert_eq!(metrics.heart_rate_bpm, Some(151));
    }

    #[test]
    fn cadence_comes_from_the_speed_sensor_before_the_trainer() {
        let mut speed = reading(DeviceRole::SpeedCadence, None, None);
        speed.cadence_rpm = Some(88);
        let mut trainer = reading(DeviceRole::Controllable, None, Some(200));
        trainer.cadence_rpm = Some(91);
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
}
