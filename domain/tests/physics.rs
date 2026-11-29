use auuki_domain::physics::{
    Model, ModelConfig, PowerQuery, SpeedQuery, SpeedState, TrainerQuery,
};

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

fn sin_beta(slope: f64) -> f64 {
    slope / (slope * slope + 1.0).sqrt()
}

#[test]
fn virtual_speed_cf_reaches_the_steady_state_speed() {
    let model = racing_model();
    let mut state = SpeedState::default();
    for _ in 0..70 {
        state = model.virtual_speed_cf(SpeedQuery {
            power: 180.0,
            dt: Some(1.0),
            speed: Some(state.speed),
            distance: Some(state.distance),
            altitude: Some(state.altitude),
            ascent: Some(state.ascent),
            ..Default::default()
        });
    }

    // Reference value from the browser model at the same inputs.
    assert!(
        (state.speed - 8.220533107626451).abs() < 1e-9,
        "flat 180 W settled at {} m/s",
        state.speed
    );

    let predicted = model
        .power_to_max_speed(PowerQuery {
            power: 180.0,
            acceleration: Some(state.acceleration),
            ..Default::default()
        })
        .expect("the cubic has a real root");
    assert!(
        (state.speed - predicted).abs() * 3.6 < 0.015,
        "cf reached {} m/s, steady state is {predicted} m/s",
        state.speed
    );
}

#[test]
fn virtual_speed_cf_accumulates_climb_only_ascent() {
    let model = racing_model();
    let slope = 0.02;
    let mut state = SpeedState::default();
    for _ in 0..70 {
        state = model.virtual_speed_cf(SpeedQuery {
            power: 200.0,
            slope: Some(slope),
            dt: Some(1.0),
            speed: Some(state.speed),
            distance: Some(state.distance),
            altitude: Some(state.altitude),
            ascent: Some(state.ascent),
            ..Default::default()
        });
    }

    let climbed = state.distance * sin_beta(slope);
    assert!(
        (state.altitude - climbed).abs() < 1e-9,
        "altitude {} should equal the climb {climbed}",
        state.altitude
    );
    assert!(
        (state.ascent - climbed).abs() < 1e-9,
        "ascent {} should equal the climb {climbed}",
        state.ascent
    );

    // A two percent grade costs speed against the same power on the flat.
    let flat = model
        .power_to_max_speed(PowerQuery {
            power: 200.0,
            ..Default::default()
        })
        .expect("the cubic has a real root");
    assert!(state.speed < flat);
}

#[test]
fn virtual_speed_cf_keeps_ascent_on_a_descent() {
    let model = racing_model();
    let state = model.virtual_speed_cf(SpeedQuery {
        power: 0.0,
        slope: Some(-0.02),
        speed: Some(8.0),
        altitude: Some(50.0),
        ascent: Some(3.0),
        ..Default::default()
    });

    assert!(state.speed > 0.0);
    assert!(state.altitude < 50.0);
    assert_eq!(state.ascent, 3.0, "a descent adds no ascent");
}

#[test]
fn virtual_speed_cf_stops_below_a_tenth_metre_per_second() {
    let model = racing_model();
    let state = model.virtual_speed_cf(SpeedQuery {
        power: 0.0,
        speed: Some(0.05),
        ..Default::default()
    });

    assert_eq!(state.speed, 0.0);
}

#[test]
fn virtual_speed_carries_the_climb_odometer_through() {
    let model = racing_model();
    let state = model.virtual_speed(SpeedQuery {
        power: 150.0,
        ascent: Some(12.0),
        ..Default::default()
    });

    assert_eq!(state.ascent, 12.0, "virtual speed does not model ascent");
}

#[test]
fn trainer_speed_advances_the_odometer_from_the_measured_speed() {
    let model = racing_model();
    let slope = 0.02;
    let state = model.trainer_speed(TrainerQuery {
        slope: Some(slope),
        dt: Some(0.5),
        speed: Some(10.0),
        speed_previous: Some(8.0),
        distance: Some(100.0),
        altitude: Some(10.0),
        ascent: Some(2.0),
    });

    let travelled = 10.0 * 0.5;
    let climbed = travelled * sin_beta(slope);
    assert!((state.acceleration - 4.0).abs() < 1e-12);
    assert!((state.distance - (100.0 + travelled)).abs() < 1e-12);
    assert!((state.altitude - (10.0 + climbed)).abs() < 1e-12);
    assert!((state.ascent - (2.0 + climbed)).abs() < 1e-12);
}

#[test]
fn trainer_speed_floors_altitude_and_skips_ascent_on_a_descent() {
    let model = racing_model();
    let state = model.trainer_speed(TrainerQuery {
        slope: Some(-0.02),
        speed: Some(10.0),
        speed_previous: Some(10.0),
        altitude: Some(1.0),
        ascent: Some(1.0),
        ..Default::default()
    });

    assert_eq!(state.acceleration, 0.0);
    assert_eq!(state.distance, 10.0);
    assert!(state.altitude < 1.0);
    assert_eq!(state.ascent, 1.0, "a descent adds no ascent");

    let underground = model.trainer_speed(TrainerQuery {
        slope: Some(-0.5),
        speed: Some(10.0),
        altitude: Some(0.0),
        ..Default::default()
    });
    assert_eq!(underground.altitude, 0.0, "altitude never goes negative");
}
