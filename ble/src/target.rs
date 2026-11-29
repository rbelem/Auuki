//! Trainer targets and the per-protocol encoders.
//!
//! One target, three wire formats. The chosen [`ControlService`] decides the bytes,
//! so callers speak in watts, percent and grade and never build frames.

use crate::fec;
use crate::ftms::control_point::{ControlCommand, OP_REQUEST_CONTROL};
use crate::profile::ControlService;
use crate::EncodeError;

/// The simulation parameters a SIM target carries.
///
/// Defaults are the ones the JS control point applies when only a grade is set:
/// 0.1 m/s wind, 0.004 rolling resistance, 0.51 kg/m wind resistance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimulationParameters {
    pub wind_speed_mps: f64,
    pub grade_percent: f64,
    pub crr: f64,
    pub wind_resistance_kg_per_m: f64,
}

impl Default for SimulationParameters {
    fn default() -> Self {
        Self {
            wind_speed_mps: 0.1,
            grade_percent: 0.0,
            crr: 0.004,
            wind_resistance_kg_per_m: 0.51,
        }
    }
}

impl SimulationParameters {
    /// What `setSimulation({grade})` sends in the app.
    pub fn with_grade(grade_percent: f64) -> Self {
        Self {
            grade_percent,
            ..Self::default()
        }
    }
}

/// A target the app sets. Erg and resistance are also `ControlMode`s in the
/// session; this enum is the wire-level request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrainerTarget {
    /// ERG: hold this power in watts.
    Power { watts: u16 },
    /// SIM: hold this grade with the default road and wind model.
    Simulation(SimulationParameters),
    /// Resistance mode, whole percent in the app's -100..100 range.
    Resistance { percent: i16 },
}

/// Ask for control. FTMS has an explicit request; WCPS has an unlock code; FEC
/// needs neither.
pub fn request_control(control: ControlService) -> Vec<u8> {
    match control {
        ControlService::Ftms => vec![OP_REQUEST_CONTROL],
        ControlService::Wcps => crate::wcps::request_control().to_vec(),
        ControlService::Fec => Vec::new(),
    }
}

/// Encode a target for the control service that was selected at setup.
pub fn encode_target(
    control: ControlService,
    target: TrainerTarget,
) -> Result<Vec<u8>, EncodeError> {
    match (control, target) {
        (ControlService::Ftms, TrainerTarget::Power { watts }) => {
            Ok(ControlCommand::SetPowerTarget { watts }.encode())
        }
        (ControlService::Ftms, TrainerTarget::Simulation(params)) => {
            Ok(ControlCommand::SetSimulation(params).encode())
        }
        (ControlService::Ftms, TrainerTarget::Resistance { percent }) => {
            Ok(ControlCommand::SetResistanceTarget { percent }.encode())
        }
        (ControlService::Fec, TrainerTarget::Power { watts }) => {
            Ok(fec::frame::wrap(fec::pages::encode_target_power(watts)).to_vec())
        }
        (ControlService::Fec, TrainerTarget::Simulation(params)) => {
            Ok(fec::frame::wrap(fec::pages::encode_track_resistance(params)).to_vec())
        }
        (ControlService::Fec, TrainerTarget::Resistance { percent }) => {
            Ok(fec::frame::wrap(fec::pages::encode_basic_resistance(percent)).to_vec())
        }
        (ControlService::Wcps, TrainerTarget::Power { watts }) => Ok(crate::wcps::set_erg(watts)),
        (ControlService::Wcps, TrainerTarget::Simulation(params)) => {
            Ok(crate::wcps::set_grade(params.grade_percent))
        }
        // Wahoo exposes resistance as a grade, not as a percentage.
        (ControlService::Wcps, TrainerTarget::Resistance { .. }) => Err(EncodeError::Unsupported),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ftms_erg_is_the_sig_power_target() {
        assert_eq!(
            encode_target(ControlService::Ftms, TrainerTarget::Power { watts: 250 }),
            Ok(vec![0x05, 0xFA, 0x00])
        );
    }

    #[test]
    fn fec_erg_is_a_full_acknowledged_data_frame() {
        let frame = encode_target(ControlService::Fec, TrainerTarget::Power { watts: 200 })
            .expect("FEC encodes ERG");
        assert_eq!(frame.len(), 13);
        assert_eq!(&frame[..4], &[0xA4, 0x09, 0x4F, 0x05]);
        assert_eq!(frame[4], 49);
        assert_eq!(&frame[10..12], &[0x20, 0x03]);
        assert_eq!(frame[12], frame[..12].iter().fold(0u8, |a, b| a ^ b));
    }

    #[test]
    fn wcps_cannot_express_a_percentage() {
        assert_eq!(
            encode_target(
                ControlService::Wcps,
                TrainerTarget::Resistance { percent: 10 }
            ),
            Err(EncodeError::Unsupported)
        );
    }

    #[test]
    fn each_control_service_has_its_own_request() {
        assert_eq!(request_control(ControlService::Ftms), vec![0x00]);
        assert_eq!(
            request_control(ControlService::Wcps),
            vec![0x20, 0xEE, 0xFC]
        );
        assert!(request_control(ControlService::Fec).is_empty());
    }
}
