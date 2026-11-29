use auuki_domain::physics::{Model, ModelConfig, PowerQuery, SpeedQuery, SpeedState};

fn racing_model() -> Model {
    Model::new(ModelConfig {
        spoke_drag: true,
        bearing_loss: true,
        wheel_inertia: true,
        dynamic_crr: true,
        ..ModelConfig::default()
    })
}

#[test]
fn power_to_max_speed_matches_the_reference_curve() {
    let model = racing_model();
    let expected = [
        (100.0, 23.432924360367274),
        (120.0, 25.189052126217685),
        (140.0, 26.74838013569652),
        (160.0, 28.157617078281067),
        (180.0, 29.448007183812937),
        (200.0, 30.64158051826261),
        (220.0, 31.75451044656484),
        (240.0, 32.79905643261226),
        (260.0, 33.78475556200895),
        (280.0, 34.71918831599576),
        (300.0, 35.608490046695934),
        (320.0, 36.45770380681783),
    ];

    for (power, kmh) in expected {
        let speed = model
            .power_to_max_speed(PowerQuery {
                power,
                drivetrain_loss: Some(0.02),
                ..Default::default()
            })
            .expect("the cubic has a real root");
        let actual = speed * 3.6;
        assert!(
            (actual - kmh).abs() < 1e-6,
            "{power} W: expected {kmh} km/h, got {actual} km/h"
        );
    }
}

#[test]
fn virtual_speed_converges_and_stops() {
    let model = racing_model();

    let mut state = SpeedState::default();
    for _ in 0..70 {
        state = model.virtual_speed(SpeedQuery {
            power: 180.0,
            dt: Some(1.0),
            speed: Some(state.speed),
            distance: Some(state.distance),
            altitude: Some(state.altitude),
            ..Default::default()
        });
    }

    let predicted = model
        .power_to_max_speed(PowerQuery {
            power: 180.0,
            acceleration: Some(state.acceleration),
            ..Default::default()
        })
        .expect("the cubic has a real root");
    let reached = state.speed;
    assert!(
        (reached - predicted).abs() * 3.6 < 0.015,
        "reached {reached} m/s, predicted {predicted} m/s"
    );

    let mut coasting = SpeedState {
        speed: predicted,
        ..Default::default()
    };
    let mut ticks = 0;
    while coasting.speed > 0.0 {
        coasting = model.virtual_speed(SpeedQuery {
            power: 0.0,
            dt: Some(0.25),
            speed: Some(coasting.speed),
            distance: Some(coasting.distance),
            altitude: Some(coasting.altitude),
            ..Default::default()
        });
        ticks += 1;
        assert!(ticks < 2000, "coasting did not stop");
    }
}
