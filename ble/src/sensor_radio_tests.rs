use super::*;

#[test]
fn a_heart_rate_notification_becomes_a_tagged_reading() {
    // flags 0x00, uint8 heart rate 81, as the HRS golden frame in hrs.
    let event = decode(
        crate::uuids::HEART_RATE_MEASUREMENT,
        &[0x00, 81],
        &mut Default::default(),
    )
    .expect("frame decodes")
    .expect("a heart rate frame yields a reading");
    assert_eq!(
        event,
        LinkEvent::Reading(SensorReading::HeartRate {
            bpm: 81,
            rr_interval_s: Vec::new(),
        })
    );
}

#[test]
fn a_speed_cadence_notification_yields_cadence_and_speed() {
    let mut derived = crate::cscs::CadenceSpeed::default();
    let first = decode(
        crate::uuids::SPEED_CADENCE_MEASUREMENT,
        &[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &mut derived,
    )
    .expect("frame decodes")
    .expect("a CSC frame yields a reading");
    assert_eq!(
        first,
        LinkEvent::Reading(SensorReading::SpeedCadence {
            cadence_rpm: Some(0),
            speed_kph: Some(0.0),
        })
    );
    let second = decode(
        crate::uuids::SPEED_CADENCE_MEASUREMENT,
        &[0x03, 40, 0, 0, 0, 0x00, 0x50, 10, 0, 0x00, 0x28],
        &mut derived,
    )
    .expect("frame decodes")
    .expect("a CSC frame yields a reading");
    assert_eq!(
        second,
        LinkEvent::Reading(SensorReading::SpeedCadence {
            cadence_rpm: Some(60),
            speed_kph: Some(30.31),
        })
    );
}

#[test]
fn a_cadence_only_notification_reports_no_speed() {
    let mut derived = crate::cscs::CadenceSpeed::default();
    // Crank-only frames: 2 revolutions at 1 s, then 12 at 11 s, so 60 rpm.
    let first = decode(
        crate::uuids::SPEED_CADENCE_MEASUREMENT,
        &[0x02, 0x02, 0x00, 0x00, 0x04],
        &mut derived,
    )
    .expect("frame decodes")
    .expect("a cadence-only frame still yields a reading");
    assert_eq!(
        first,
        LinkEvent::Reading(SensorReading::SpeedCadence {
            cadence_rpm: Some(0),
            speed_kph: None,
        })
    );
    let second = decode(
        crate::uuids::SPEED_CADENCE_MEASUREMENT,
        &[0x02, 0x0C, 0x00, 0x00, 0x2C],
        &mut derived,
    )
    .expect("frame decodes")
    .expect("a cadence-only frame still yields a reading");
    assert_eq!(
        second,
        LinkEvent::Reading(SensorReading::SpeedCadence {
            cadence_rpm: Some(60),
            speed_kph: None,
        }),
        "a cadence-only sensor reports no speed"
    );
}

#[test]
fn a_standalone_power_frame_becomes_a_power_reading() {
    // The CPS reference frame, 33 W; the trainer path uses the same decoder.
    let event = decode(
        crate::uuids::CYCLING_POWER_MEASUREMENT,
        &[
            0x30, 0x00, 0x21, 0x00, 0x2A, 0x00, 0x00, 0x00, 0xC4, 0x60, 0x12, 0x00, 0xF7, 0x04,
        ],
        &mut Default::default(),
    )
    .expect("frame decodes")
    .expect("a CPS frame yields a reading");
    assert_eq!(
        event,
        LinkEvent::Reading(SensorReading::Power {
            watts: 33,
            cadence_rpm: Some(0),
            speed_kph: Some(0.0),
        })
    );
}

#[test]
fn cps_revolution_counters_become_cadence_and_speed() {
    // Two frames one second apart: four wheel turns and one crank turn.
    let mut derived = crate::cscs::CadenceSpeed::default();
    let first = [
        0x30, 0x00, 0xC8, 0x00, 0, 0, 0, 0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let second = [
        0x30, 0x00, 0xC8, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x08, 0x01, 0x00, 0x00, 0x04,
    ];
    let _ = decode(
        crate::uuids::CYCLING_POWER_MEASUREMENT,
        &first,
        &mut derived,
    )
    .expect("frame decodes");
    let event = decode(
        crate::uuids::CYCLING_POWER_MEASUREMENT,
        &second,
        &mut derived,
    )
    .expect("frame decodes")
    .expect("a CPS frame yields a reading");
    assert_eq!(
        event,
        LinkEvent::Reading(SensorReading::Power {
            watts: 200,
            cadence_rpm: Some(60),
            speed_kph: Some(30.31),
        })
    );
}

#[test]
fn a_moxy_frame_becomes_a_tagged_reading() {
    let event = decode(
        crate::uuids::SMO2_SENSOR_DATA,
        &[0xCB, 0x06, 0x15, 0x02, 0x16, 0x02, 0xC0, 0x04, 0x00],
        &mut Default::default(),
    )
    .expect("frame decodes")
    .expect("a Moxy frame yields a reading");
    assert_eq!(
        event,
        LinkEvent::Reading(SensorReading::SmO2 {
            sensor_count: 1739,
            current_percent: 53.3,
            total_hemoglobin_gdl: 12.16,
        })
    );
}

#[test]
fn a_core_temperature_frame_becomes_a_tagged_reading() {
    let event = decode(
        crate::uuids::CORE_BODY_TEMPERATURE,
        &[0x17, 0xE4, 0x0E, 0x07, 0x0F, 0x00, 0x00, 0x13, 0x82],
        &mut Default::default(),
    )
    .expect("frame decodes")
    .expect("a CORE frame yields a reading");
    assert_eq!(
        event,
        LinkEvent::Reading(SensorReading::CoreTemp {
            core_c: 38.12,
            skin_c: Some(38.47),
            heart_rate_bpm: Some(130),
        })
    );
}

#[test]
fn an_open_bike_control_frame_becomes_button_input() {
    let event = decode(
        crate::uuids::OPEN_BIKE_CONTROL_BUTTON_STATE,
        &[0x01, 0x01, 0x01],
        &mut Default::default(),
    )
    .expect("frame decodes")
    .expect("a button frame yields control input");
    let LinkEvent::Control(ControlMessage::Buttons(messages)) = event else {
        panic!("OBC yields button messages, not a metric");
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].action, crate::ButtonAction::ShiftUp);
    assert_eq!(messages[0].state, crate::ButtonState::Pressed);
}

#[test]
fn a_race_controller_button_frame_becomes_control_input() {
    let event = decode(
        crate::uuids::RACE_CONTROLLER_MEASUREMENT,
        &[0x07, 0x00, 0x00, 0x01, 0x01],
        &mut Default::default(),
    )
    .expect("frame decodes")
    .expect("a button frame yields control input");
    assert_eq!(
        event,
        LinkEvent::Control(ControlMessage::RaceController(
            crate::RaceControllerMessage::Buttons {
                plus: true,
                minus: false,
            }
        ))
    );
}

#[test]
fn a_frame_on_a_characteristic_without_a_codec_yields_no_event() {
    assert_eq!(
        decode(
            crate::uuids::BATTERY_LEVEL,
            &[0x64],
            &mut Default::default()
        ),
        Ok(None)
    );
}

#[test]
fn a_truncated_heart_rate_frame_is_a_protocol_error_not_a_sample() {
    assert!(matches!(
        decode(
            crate::uuids::HEART_RATE_MEASUREMENT,
            &[0x01],
            &mut Default::default()
        ),
        Err(SourceError::Protocol(_))
    ));
}

#[test]
fn every_decodable_role_subscribes_to_its_characteristic() {
    for (role, characteristic) in [
        (
            DeviceRole::HeartRate,
            GattCharacteristic::HeartRateMeasurement,
        ),
        (
            DeviceRole::SpeedCadence,
            GattCharacteristic::SpeedCadenceMeasurement,
        ),
        (
            DeviceRole::PowerMeter,
            GattCharacteristic::CyclingPowerMeasurement,
        ),
        (DeviceRole::SmO2, GattCharacteristic::SmO2SensorData),
        (
            DeviceRole::CoreTemp,
            GattCharacteristic::CoreBodyTemperature,
        ),
        (
            DeviceRole::OpenBikeControl,
            GattCharacteristic::OpenBikeControlButtonState,
        ),
        (
            DeviceRole::RaceController,
            GattCharacteristic::RaceControllerMeasurement,
        ),
    ] {
        assert_eq!(measurement_characteristic(role), Some(characteristic));
    }
    assert_eq!(measurement_characteristic(DeviceRole::Generic), None);
    assert_eq!(measurement_characteristic(DeviceRole::Controllable), None);
}

#[test]
fn a_role_without_a_codec_never_connects() {
    let mut radio = SensorRadio::new().expect("a runtime needs no adapter");
    let error = radio
        .connect("aa:bb", DeviceRole::Generic, Duration::from_millis(1))
        .expect_err("no codec for Generic");
    assert_eq!(error, SourceError::DeviceNotFound);
    assert!(!radio.is_connected("aa:bb"));
}

#[test]
fn an_empty_radio_reports_a_closed_link_rather_than_hanging() {
    let mut radio = SensorRadio::new().expect("a runtime needs no adapter");
    assert_eq!(
        radio.poll_events(Duration::from_millis(1)),
        Err(SourceError::LinkClosed)
    );
    assert_eq!(radio.close("aa:bb"), Err(SourceError::DeviceNotFound));
    radio.close_all();
}
