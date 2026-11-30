//! The one conversion from a wire target to a trainer control write.
//!
//! The protocol speaks in rider units. The BLE crate speaks in the frames a
//! trainer understands. Keeping the conversion here stops the radio thread from
//! inventing a scale and keeps virtual gear out of the control point.

use auuki_ble::{SimulationParameters, TrainerTarget};
use auuki_protocol::Target;

/// Map a wire target to a trainer write, or `None` when the target is not a
/// trainer command.
pub fn trainer_target(target: Target) -> Option<TrainerTarget> {
    match target {
        Target::Erg { watts } => Some(TrainerTarget::Power { watts }),
        Target::Sim { grade_pct } => Some(TrainerTarget::Simulation(
            SimulationParameters::with_grade(f64::from(grade_pct)),
        )),
        Target::Resistance { level } => Some(TrainerTarget::Resistance {
            percent: resistance_percent(level),
        }),
        // Virtual gear is an OBC-reported display value, not a trainer target
        // (ticket #25): the trainer has no gear control, and the last reported
        // gear is shown from ControlState instead.
        Target::VirtualGear { .. } => None,
    }
}

/// The wire level is a whole percent on the UI's 0..100 resistance scale; the
/// FTMS field is -100..100 percent, so a level above 100 is clamped.
pub fn resistance_percent(level: u8) -> i16 {
    i16::from(level.min(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erg_is_a_power_target() {
        assert_eq!(
            trainer_target(Target::Erg { watts: 250 }),
            Some(TrainerTarget::Power { watts: 250 })
        );
    }

    #[test]
    fn a_slope_is_a_simulation_target_with_the_default_road_model() {
        assert_eq!(
            trainer_target(Target::Sim { grade_pct: 4.0 }),
            Some(TrainerTarget::Simulation(SimulationParameters::with_grade(
                4.0
            )))
        );
    }

    #[test]
    fn resistance_is_a_whole_percent() {
        assert_eq!(
            trainer_target(Target::Resistance { level: 30 }),
            Some(TrainerTarget::Resistance { percent: 30 })
        );
        assert_eq!(resistance_percent(255), 100);
    }

    #[test]
    fn virtual_gear_is_not_a_control_write() {
        assert_eq!(trainer_target(Target::VirtualGear { gear: 7 }), None);
    }
}
