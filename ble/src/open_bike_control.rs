//! OpenBikeControl button-state messages (characteristic 0xD273F681).
//!
//! src/ble/obc/*.js is the reference. A frame starts with message type 0x01,
//! then carries (button id, state) pairs. Virtual-gear paddles, UI controls and
//! training controls share the id space, so a pair is decoded by trying the three
//! tables in the reference's order.
//!
//! The decoder reports what the button said. Turning a button into a ride command
//! needs the current control mode and watch status, so that mapping belongs to the
//! service, not here.

/// The first byte of a button-state frame.
pub const BUTTON_STATE_MESSAGE: u8 = 0x01;

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonAction {
    ShiftUp,
    ShiftDown,
    GearSet,
    ChainringSet,
    CassetteSet,
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Menu,
    Home,
    SteerLeft,
    SteerRight,
    Brake,
    SteeringAngle,
    Camera,
    HudToggle,
    MapToggle,
    Spectate,
    IncreaseDifficulty,
    DecreaseDifficulty,
    SkipInterval,
    Pause,
    Resume,
    Lap,
    PreviousInterval,
    Uturn,
    ChangeMode,
    TakeABreak,
    JoinRider,
    ChangeRoute,
    CruiseControl,
}

/// How a button reports its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Digital,
    Gear,
    Brake,
    Angle,
    Camera,
    Cruise,
}

/// The state byte, interpreted per button kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonState {
    Released,
    Pressed,
    Value,
    Noop,
    Unavailable,
}

/// One decoded button report.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonMessage {
    pub id: u8,
    pub action: ButtonAction,
    pub kind: ButtonKind,
    pub state: ButtonState,
    /// The scaled value for a Value state: gear number, brake percent,
    /// steering degrees, camera number or cruise watts.
    pub value: Option<f32>,
}

/// Decode one button-state notification into zero or more messages.
pub fn decode_frame(bytes: &[u8]) -> Vec<ButtonMessage> {
    if bytes.first().copied() != Some(BUTTON_STATE_MESSAGE) {
        return Vec::new();
    }
    let mut messages = Vec::new();
    let mut index = 1;
    while index + 1 < bytes.len() {
        if let Some(message) = decode_pair(bytes[index], bytes[index + 1]) {
            messages.push(message);
        }
        index += 2;
    }
    messages
}

/// Decode one (button id, state) pair.
pub fn decode_pair(id: u8, state: u8) -> Option<ButtonMessage> {
    decode_virtual_gear(id, state)
        .or_else(|| decode_ui(id, state))
        .or_else(|| decode_training(id, state))
}

fn message(
    id: u8,
    action: ButtonAction,
    kind: ButtonKind,
    state: ButtonState,
    value: Option<f32>,
) -> ButtonMessage {
    ButtonMessage {
        id,
        action,
        kind,
        state,
        value,
    }
}

fn digital(id: u8, action: ButtonAction, state: u8) -> Option<ButtonMessage> {
    let state = match state {
        0x00 => ButtonState::Released,
        0x01 => ButtonState::Pressed,
        _ => return None,
    };
    Some(message(id, action, ButtonKind::Digital, state, None))
}

fn decode_virtual_gear(id: u8, state: u8) -> Option<ButtonMessage> {
    match id {
        0x01 => digital(id, ButtonAction::ShiftUp, state),
        0x02 => digital(id, ButtonAction::ShiftDown, state),
        0x03..=0x05 => {
            let action = match id {
                0x03 => ButtonAction::GearSet,
                0x04 => ButtonAction::ChainringSet,
                _ => ButtonAction::CassetteSet,
            };
            let (state, value) = match state {
                0x00 => (ButtonState::Released, None),
                0x01 => (ButtonState::Noop, None),
                _ => (ButtonState::Value, Some(f32::from(state - 1))),
            };
            Some(message(id, action, ButtonKind::Gear, state, value))
        }
        _ => None,
    }
}

fn decode_ui(id: u8, state: u8) -> Option<ButtonMessage> {
    let action = match id {
        0x10 => ButtonAction::Up,
        0x11 => ButtonAction::Down,
        0x12 => ButtonAction::Left,
        0x13 => ButtonAction::Right,
        0x14 => ButtonAction::Select,
        0x15 => ButtonAction::Back,
        0x16 => ButtonAction::Menu,
        0x17 => ButtonAction::Home,
        0x18 => ButtonAction::SteerLeft,
        0x19 => ButtonAction::SteerRight,
        0x44 => ButtonAction::HudToggle,
        0x45 => ButtonAction::MapToggle,
        0x46 => ButtonAction::Spectate,
        0x1A => return decode_brake(id, state),
        0x1B => return decode_steering_angle(id, state),
        0x40 => return decode_camera(id, state),
        _ => return None,
    };
    digital(id, action, state)
}

fn decode_brake(id: u8, state: u8) -> Option<ButtonMessage> {
    let (state, value) = match state {
        0x00 => (ButtonState::Released, None),
        0x01 => (ButtonState::Pressed, Some(100.0)),
        _ => (
            ButtonState::Value,
            Some(f32::from(state.saturating_sub(1).min(200))),
        ),
    };
    Some(message(
        id,
        ButtonAction::Brake,
        ButtonKind::Brake,
        state,
        value,
    ))
}

fn decode_steering_angle(id: u8, state: u8) -> Option<ButtonMessage> {
    let (state, value) = match state {
        0x00 => (ButtonState::Unavailable, None),
        0x01 | 0xFF => (ButtonState::Noop, None),
        _ => (ButtonState::Value, Some((f32::from(state) - 128.0) * 0.5)),
    };
    Some(message(
        id,
        ButtonAction::SteeringAngle,
        ButtonKind::Angle,
        state,
        value,
    ))
}

fn decode_camera(id: u8, state: u8) -> Option<ButtonMessage> {
    let (state, value) = match state {
        0x00 => (ButtonState::Released, None),
        0x01 => (ButtonState::Pressed, None),
        0x02..=0x1F => (ButtonState::Value, Some(f32::from(state))),
        _ => return None,
    };
    Some(message(
        id,
        ButtonAction::Camera,
        ButtonKind::Camera,
        state,
        value,
    ))
}

fn decode_training(id: u8, state: u8) -> Option<ButtonMessage> {
    let action = match id {
        0x30 => ButtonAction::IncreaseDifficulty,
        0x31 => ButtonAction::DecreaseDifficulty,
        0x32 => ButtonAction::SkipInterval,
        0x33 => ButtonAction::Pause,
        0x34 => ButtonAction::Resume,
        0x35 => ButtonAction::Lap,
        0x36 => ButtonAction::PreviousInterval,
        0x37 => ButtonAction::Uturn,
        0x38 => ButtonAction::ChangeMode,
        0x39 => ButtonAction::TakeABreak,
        0x3A => ButtonAction::JoinRider,
        0x3B => ButtonAction::ChangeRoute,
        0x3C => return decode_cruise(id, state),
        _ => return None,
    };
    digital(id, action, state)
}

fn decode_cruise(id: u8, state: u8) -> Option<ButtonMessage> {
    let (state, value) = match state {
        0x00 => (ButtonState::Released, None),
        0x01 => (ButtonState::Pressed, None),
        0x02..=0x09 => (ButtonState::Noop, None),
        _ => (ButtonState::Value, Some(f32::from(state) * 5.0)),
    };
    Some(message(
        id,
        ButtonAction::CruiseControl,
        ButtonKind::Cruise,
        state,
        value,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_paddle_press_decodes() {
        let messages = decode_frame(&[0x01, 0x01, 0x01]);
        assert_eq!(
            messages,
            vec![message(
                0x01,
                ButtonAction::ShiftUp,
                ButtonKind::Digital,
                ButtonState::Pressed,
                None
            )]
        );
    }

    #[test]
    fn a_released_paddle_is_visible() {
        let messages = decode_frame(&[0x01, 0x02, 0x00]);
        assert_eq!(messages[0].action, ButtonAction::ShiftDown);
        assert_eq!(messages[0].state, ButtonState::Released);
    }

    #[test]
    fn a_direct_gear_pick_carries_its_gear() {
        let messages = decode_frame(&[0x01, 0x03, 0x08]);
        assert_eq!(messages[0].action, ButtonAction::GearSet);
        assert_eq!(messages[0].state, ButtonState::Value);
        assert_eq!(messages[0].value, Some(7.0));
    }

    #[test]
    fn a_full_brake_pull_reports_one_hundred_percent() {
        let messages = decode_frame(&[0x01, 0x1A, 0x01]);
        assert_eq!(messages[0].action, ButtonAction::Brake);
        assert_eq!(messages[0].state, ButtonState::Pressed);
        assert_eq!(messages[0].value, Some(100.0));
    }

    #[test]
    fn steering_is_half_a_degree_per_step_from_center() {
        let messages = decode_frame(&[0x01, 0x1B, 0x7E]);
        assert_eq!(messages[0].action, ButtonAction::SteeringAngle);
        assert_eq!(messages[0].value, Some(-1.0));
    }

    #[test]
    fn cruise_reads_absolute_watts_from_ten_up() {
        let messages = decode_frame(&[0x01, 0x3C, 0x0A]);
        assert_eq!(messages[0].action, ButtonAction::CruiseControl);
        assert_eq!(messages[0].state, ButtonState::Value);
        assert_eq!(messages[0].value, Some(50.0));
    }

    #[test]
    fn several_pairs_in_one_frame_all_decode() {
        let messages = decode_frame(&[0x01, 0x32, 0x01, 0x34, 0x01]);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].action, ButtonAction::SkipInterval);
        assert_eq!(messages[1].action, ButtonAction::Resume);
    }

    #[test]
    fn a_foreign_message_type_is_ignored() {
        assert!(decode_frame(&[0x02, 0x01, 0x01]).is_empty());
        assert!(decode_frame(&[]).is_empty());
    }

    #[test]
    fn an_unknown_id_and_an_odd_tail_are_dropped() {
        assert!(decode_frame(&[0x01, 0x77, 0x01]).is_empty());
        assert_eq!(decode_frame(&[0x01, 0x01, 0x01, 0xFF]).len(), 1);
    }
}
