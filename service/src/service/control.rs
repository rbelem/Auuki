//! Rider targets and the control-point writes they become.
//!
//! The reducer decides a mode; the core keeps the wire target authoritative and
//! this module turns it into a trainer request. A write happens only when the
//! target changes, and again on every link-up because a reconnect resets the
//! control point.

use crate::radio::RadioRequest;
use crate::rpc::{ControlState, ServiceEventBody, Target};
use crate::session::ControlMode;

use super::Core;

impl Core {
    /// Make a target authoritative and send it to the trainer when it changed.
    /// Virtual gear is a reported display value, not a control write, so it only
    /// updates the control state and the metrics.
    pub(super) fn set_control_target(&mut self, target: Target) {
        if self.control.target == Some(target) {
            return;
        }
        self.control = ControlState {
            target: Some(target),
        };
        self.publish(ServiceEventBody::Control(self.control));
        self.send_target(target);
    }

    /// Apply a mode the reducer chose. The reducer carries the slope for SIM; ERG
    /// and resistance have no amount in the effect, so an existing target of that
    /// mode is re-sent and a missing one is left to the rider.
    pub(super) fn apply_control_mode(&mut self, mode: ControlMode) {
        let target = match mode {
            ControlMode::Sim => Target::Sim {
                grade_pct: self.session.slope_target as f32,
            },
            ControlMode::Erg => match self.control.target {
                Some(target @ Target::Erg { .. }) => target,
                _ => return,
            },
            ControlMode::Resistance => match self.control.target {
                Some(target @ Target::Resistance { .. }) => target,
                _ => return,
            },
            ControlMode::VirtualGear => return,
        };
        self.set_control_target(target);
    }

    /// Hand one target to the trainer thread. The mapping lives in `target`, so a
    /// virtual gear never becomes a control write.
    fn send_target(&self, target: Target) {
        let Some(trainer_target) = crate::target::trainer_target(target) else {
            return;
        };
        let Some(handle) = self
            .radio
            .as_ref()
            .and_then(|radios| radios.trainer.as_ref())
        else {
            return;
        };
        if let Err(error) = handle.send(RadioRequest::SetTarget(trainer_target)) {
            eprintln!("radio thread is gone while sending a target: {error}");
        }
    }

    /// The trainer thread reconnected, so the authoritative target is written
    /// again: a control point reset by the link loss must not leave the rider in
    /// the wrong mode.
    pub(super) fn resend_target(&self) {
        if let Some(target) = self.control.target {
            self.send_target(target);
        }
    }

    /// Surface a trainer refusal instead of leaving the command a silent no-op.
    pub(super) fn report_error(&mut self, message: String) {
        eprintln!("trainer: {message}");
        self.publish(ServiceEventBody::Error { message });
    }
}
