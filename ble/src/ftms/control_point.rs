//! FTMS 4.16 Fitness Machine Control Point.
//!
//! Encodings mirror `src/ble/ftms/control-point.js`. Values are quantised the same
//! way: divide by the wire resolution, clamp to the field's range, floor.

use crate::target::SimulationParameters;

pub const OP_REQUEST_CONTROL: u8 = 0x00;
pub const OP_RESET: u8 = 0x01;
pub const OP_SET_RESISTANCE: u8 = 0x04;
pub const OP_SET_POWER: u8 = 0x05;
pub const OP_SET_SIMULATION: u8 = 0x11;
pub const OP_RESPONSE: u8 = 0x80;

/// A command written to the control point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ControlCommand {
    RequestControl,
    Reset,
    /// ERG target, whole watts.
    SetPowerTarget {
        watts: u16,
    },
    /// Resistance target, whole percent of the UI's -100..100 range.
    SetResistanceTarget {
        percent: i16,
    },
    SetSimulation(SimulationParameters),
}

impl ControlCommand {
    pub fn encode(&self) -> Vec<u8> {
        match *self {
            ControlCommand::RequestControl => vec![OP_REQUEST_CONTROL],
            ControlCommand::Reset => vec![OP_RESET],
            ControlCommand::SetPowerTarget { watts } => {
                let mut out = vec![OP_SET_POWER];
                out.extend_from_slice(&watts.min(65534).to_le_bytes());
                out
            }
            ControlCommand::SetResistanceTarget { percent } => {
                let raw = quantize(f64::from(percent), 0.1, -100.0, 100.0) as i16;
                let mut out = vec![OP_SET_RESISTANCE];
                out.extend_from_slice(&raw.to_le_bytes());
                out
            }
            ControlCommand::SetSimulation(params) => {
                let wind_speed = quantize(params.wind_speed_mps, 0.001, -35.56, 35.56) as i16;
                let grade = quantize(params.grade_percent, 0.01, -40.0, 40.0) as i16;
                let crr = quantize(params.crr, 0.0001, 0.0, 0.0254) as u8;
                let wind_resistance =
                    quantize(params.wind_resistance_kg_per_m, 0.01, 0.0, 1.86) as u8;
                let mut out = vec![OP_SET_SIMULATION];
                out.extend_from_slice(&wind_speed.to_le_bytes());
                out.extend_from_slice(&grade.to_le_bytes());
                out.push(crr);
                out.push(wind_resistance);
                out
            }
        }
    }
}

/// What the trainer answered. Codes from `Response.results` in the JS reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlResult {
    Success,
    NotSupported,
    InvalidParameter,
    OperationFailed,
    NotPermitted,
    UnknownError,
    Other(u8),
}

impl ControlResult {
    fn from_code(code: u8) -> Self {
        match code {
            0x01 => ControlResult::Success,
            0x02 => ControlResult::NotSupported,
            0x03 => ControlResult::InvalidParameter,
            0x04 => ControlResult::OperationFailed,
            0x05 => ControlResult::NotPermitted,
            0xFF => ControlResult::UnknownError,
            other => ControlResult::Other(other),
        }
    }
}

/// A response to a control command: response opcode, request opcode, result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlResponse {
    pub request: u8,
    pub result: ControlResult,
}

pub fn decode_response(bytes: &[u8]) -> Result<ControlResponse, crate::DecodeError> {
    use crate::DecodeError;
    if bytes.first() != Some(&OP_RESPONSE) {
        return Err(DecodeError::BadHeader);
    }
    let request = *bytes.get(1).ok_or(DecodeError::Truncated {
        field: "request opcode",
    })?;
    let code = *bytes.get(2).ok_or(DecodeError::Truncated {
        field: "result code",
    })?;
    Ok(ControlResponse {
        request,
        result: ControlResult::from_code(code),
    })
}

/// `applyResolution` + `clamp` + `floor` from the JS Spec helper.
fn quantize(value: f64, resolution: f64, min: f64, max: f64) -> i32 {
    let scaled = value / resolution;
    let lower = min / resolution;
    let upper = max / resolution;
    scaled.clamp(lower, upper).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erg_and_resistance_targets_match_the_reference() {
        assert_eq!(
            ControlCommand::SetPowerTarget { watts: 200 }.encode(),
            vec![0x05, 0xC8, 0x00]
        );
        assert_eq!(
            ControlCommand::SetResistanceTarget { percent: 50 }.encode(),
            vec![0x04, 0xF4, 0x01]
        );
        assert_eq!(
            ControlCommand::SetResistanceTarget { percent: -20 }.encode(),
            vec![0x04, 0x38, 0xFF]
        );
    }

    #[test]
    fn a_grade_only_simulation_uses_the_reference_defaults() {
        let params = SimulationParameters::with_grade(7.0);
        assert_eq!(
            ControlCommand::SetSimulation(params).encode(),
            vec![0x11, 0x64, 0x00, 0xBC, 0x02, 40, 51]
        );
    }

    #[test]
    fn simulation_values_are_clamped_to_the_field_ranges() {
        let params = SimulationParameters {
            grade_percent: 80.0,
            ..SimulationParameters::default()
        };
        assert_eq!(
            ControlCommand::SetSimulation(params).encode()[3..5],
            [0xA0, 0x0F]
        );
    }

    #[test]
    fn responses_decode_success_and_failure() {
        assert_eq!(
            decode_response(&[0x80, 0x05, 0x01]),
            Ok(ControlResponse {
                request: 0x05,
                result: ControlResult::Success
            })
        );
        assert_eq!(
            decode_response(&[0x80, 0x05, 0x03]).map(|response| response.result),
            Ok(ControlResult::InvalidParameter)
        );
        assert_eq!(
            decode_response(&[0x81, 0x05, 0x01]),
            Err(crate::DecodeError::BadHeader)
        );
        assert!(decode_response(&[0x80]).is_err());
    }
}
