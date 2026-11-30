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

// The transport crate owns the reading; the service consumes it unchanged.
pub use auuki_ble::SensorReading;

use auuki_ble::DeviceRole as BleRole;
use auuki_protocol::{DeviceSlot, Metrics};

/// Highest-priority live role that reported a given metric, in PWA order.
const POWER_PRIORITY: [BleRole; 2] = [BleRole::PowerMeter, BleRole::Controllable];
const CADENCE_PRIORITY: [BleRole; 4] = [
    BleRole::SpeedCadence,
    BleRole::PowerMeter,
    BleRole::Controllable,
    BleRole::HeartRate,
];
// A strap first, then beats the trainer carries in its own frame, then the
// CORE temperature sensor's own heart rate. CORE is a fallback, never a
// competitor for a dedicated strap.
const HEART_RATE_PRIORITY: [BleRole; 3] =
    [BleRole::HeartRate, BleRole::Controllable, BleRole::CoreTemp];
const SPEED_PRIORITY: [BleRole; 3] = [
    BleRole::SpeedCadence,
    BleRole::PowerMeter,
    BleRole::Controllable,
];

fn pick<T: Copy>(
    readings: &[SensorReading],
    order: &[BleRole],
    field: impl Fn(&SensorReading) -> Option<T> + Copy,
) -> Option<T> {
    order.iter().find_map(|wanted| {
        readings
            .iter()
            .filter(|reading| reading.role() == *wanted)
            .find_map(field)
    })
}

pub fn resolve(readings: &[SensorReading]) -> Metrics {
    Metrics {
        power_watts: pick(readings, &POWER_PRIORITY, |r| match r {
            SensorReading::Trainer { power_watts, .. } => *power_watts,
            SensorReading::Power { watts, .. } => Some(*watts),
            _ => None,
        }),
        cadence_rpm: pick(readings, &CADENCE_PRIORITY, |r| match r {
            SensorReading::Trainer { cadence_rpm, .. } => *cadence_rpm,
            SensorReading::SpeedCadence { cadence_rpm, .. } => *cadence_rpm,
            SensorReading::Power { cadence_rpm, .. } => *cadence_rpm,
            _ => None,
        }),
        speed_kph: pick(readings, &SPEED_PRIORITY, |r| match r {
            SensorReading::Trainer { speed_kph, .. } => *speed_kph,
            SensorReading::SpeedCadence { speed_kph, .. } => *speed_kph,
            SensorReading::Power { speed_kph, .. } => *speed_kph,
            _ => None,
        }),
        heart_rate_bpm: pick(readings, &HEART_RATE_PRIORITY, |r| match r {
            SensorReading::Trainer { heart_rate_bpm, .. } => *heart_rate_bpm,
            SensorReading::HeartRate { bpm, .. } => Some(*bpm),
            SensorReading::CoreTemp { heart_rate_bpm, .. } => *heart_rate_bpm,
            _ => None,
        }),
        // A Moxy and a CORE strap each own one role, so no priority list is needed.
        smo2_percent: pick(readings, &[BleRole::SmO2], |r| match r {
            SensorReading::SmO2 {
                current_percent, ..
            } => Some(*current_percent),
            _ => None,
        }),
        total_hemoglobin_gdl: pick(readings, &[BleRole::SmO2], |r| match r {
            SensorReading::SmO2 {
                total_hemoglobin_gdl,
                ..
            } => Some(*total_hemoglobin_gdl),
            _ => None,
        }),
        core_temp_c: pick(readings, &[BleRole::CoreTemp], |r| match r {
            SensorReading::CoreTemp { core_c, .. } => Some(*core_c),
            _ => None,
        }),
        skin_temp_c: pick(readings, &[BleRole::CoreTemp], |r| match r {
            SensorReading::CoreTemp { skin_c, .. } => *skin_c,
            _ => None,
        }),
        ..Metrics::default()
    }
}

/// Clear the values that were live at a stop. Averages, maxima and totals are
/// ride history and keep their own fields; current watts, beats, cadence, speed
/// and body readings do not survive the stop as if a sensor were still reporting.
pub fn clear_live(metrics: &mut Metrics) {
    metrics.power_watts = None;
    metrics.cadence_rpm = None;
    metrics.speed_kph = None;
    metrics.heart_rate_bpm = None;
    metrics.smo2_percent = None;
    metrics.total_hemoglobin_gdl = None;
    metrics.core_temp_c = None;
    metrics.skin_temp_c = None;
    metrics.power_3s_watts = None;
    metrics.interval_s = 0.0;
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
    use auuki_protocol::DeviceRole;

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
            SensorReading::Power {
                watts: 248,
                cadence_rpm: None,
                speed_kph: None,
            },
        ]);
        assert_eq!(metrics.power_watts, Some(248));
    }

    #[test]
    fn a_power_meter_cadence_and_speed_join_the_priority_order() {
        let reading = SensorReading::Power {
            watts: 248,
            cadence_rpm: Some(94),
            speed_kph: Some(31.4),
        };
        let metrics = resolve(&[trainer(Some(140), Some(250)), reading]);
        assert_eq!(
            metrics.cadence_rpm,
            Some(94),
            "meter outranks trainer cadence"
        );
        assert_eq!(
            metrics.speed_kph,
            Some(31.4),
            "meter speed follows a speed sensor"
        );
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
            cadence_rpm: Some(88),
            speed_kph: Some(30.0),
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
    fn a_cadence_only_reading_projects_cadence_without_speed() {
        let reading = SensorReading::SpeedCadence {
            cadence_rpm: Some(82),
            speed_kph: None,
        };
        let metrics = resolve(&[reading]);
        assert_eq!(metrics.cadence_rpm, Some(82));
        assert_eq!(
            metrics.speed_kph, None,
            "a cadence-only reading must not invent a speed"
        );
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
    fn a_stop_clears_the_live_values_but_not_the_ride_totals() {
        let mut metrics = Metrics {
            power_watts: Some(248),
            cadence_rpm: Some(91),
            speed_kph: Some(31.4),
            heart_rate_bpm: Some(142),
            smo2_percent: Some(53.3),
            total_hemoglobin_gdl: Some(12.16),
            core_temp_c: Some(38.12),
            skin_temp_c: Some(38.47),
            power_3s_watts: Some(246),
            interval_s: 45.0,
            power_avg_watts: Some(235),
            energy_kcal: Some(128.0),
            ..Metrics::default()
        };
        clear_live(&mut metrics);
        assert_eq!(metrics.power_watts, None);
        assert_eq!(metrics.cadence_rpm, None);
        assert_eq!(metrics.speed_kph, None);
        assert_eq!(metrics.heart_rate_bpm, None);
        assert_eq!(metrics.smo2_percent, None);
        assert_eq!(metrics.total_hemoglobin_gdl, None);
        assert_eq!(metrics.core_temp_c, None);
        assert_eq!(metrics.skin_temp_c, None);
        assert_eq!(metrics.power_3s_watts, None);
        assert_eq!(metrics.interval_s, 0.0);
        assert_eq!(metrics.power_avg_watts, Some(235), "history survives");
        assert_eq!(metrics.energy_kcal, Some(128.0), "the total survives");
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

    #[test]
    fn a_moxy_reading_projects_smo2_and_total_hemoglobin() {
        let reading = SensorReading::SmO2 {
            sensor_count: 1739,
            current_percent: 53.3,
            total_hemoglobin_gdl: 12.16,
        };
        let metrics = resolve(&[reading]);
        assert_eq!(metrics.smo2_percent, Some(53.3));
        assert_eq!(metrics.total_hemoglobin_gdl, Some(12.16));
        assert_eq!(metrics.power_watts, None);
    }

    #[test]
    fn a_core_temperature_reading_projects_core_and_skin() {
        let reading = SensorReading::CoreTemp {
            core_c: 38.12,
            skin_c: Some(38.47),
            heart_rate_bpm: None,
        };
        let metrics = resolve(&[reading]);
        assert_eq!(metrics.core_temp_c, Some(38.12));
        assert_eq!(metrics.skin_temp_c, Some(38.47));
        assert_eq!(metrics.heart_rate_bpm, None);
    }

    #[test]
    fn a_core_temperature_reading_without_skin_leaves_skin_absent() {
        let reading = SensorReading::CoreTemp {
            core_c: 38.12,
            skin_c: None,
            heart_rate_bpm: None,
        };
        let metrics = resolve(&[reading]);
        assert_eq!(metrics.core_temp_c, Some(38.12));
        assert_eq!(metrics.skin_temp_c, None);
    }

    #[test]
    fn core_heart_rate_is_the_fallback_when_no_strap_or_trainer_reports() {
        let reading = SensorReading::CoreTemp {
            core_c: 38.12,
            skin_c: None,
            heart_rate_bpm: Some(130),
        };
        let metrics = resolve(std::slice::from_ref(&reading));
        assert_eq!(metrics.heart_rate_bpm, Some(130));

        let with_trainer = resolve(&[trainer(Some(151), Some(200)), reading.clone()]);
        assert_eq!(
            with_trainer.heart_rate_bpm,
            Some(151),
            "a trainer's own beats outrank the temperature sensor's fallback"
        );

        let with_strap = resolve(&[trainer(Some(151), Some(200)), reading, strap(142)]);
        assert_eq!(
            with_strap.heart_rate_bpm,
            Some(142),
            "a dedicated strap outranks both"
        );
    }
}
