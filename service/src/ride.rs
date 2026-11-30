//! Distance and altitude accumulated from the resolved speed.
//!
//! The service owns the odometer. A role link or the trainer reports a speed; this
//! module integrates it once per started second with the trapezoid rule, so the FIT
//! record and the live metrics read the same number. Altitude is the integral of
//! horizontal distance against the active grade, never a separately reported value.
//!
//! Pure and clock-free: the caller passes the elapsed step, which keeps a paused
//! second from moving the rider.

/// Running distance and altitude for one ride.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RidePath {
    distance_m: Option<f64>,
    altitude_m: Option<f64>,
    previous_speed_mps: f64,
}

impl RidePath {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a fresh ride: the next sample begins at zero and a standing start.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Integrate one tick. A missing speed leaves the odometer where it was; a
    /// grade only routes distance into altitude, it never changes the distance.
    pub fn advance(&mut self, speed_mps: Option<f64>, grade_pct: Option<f64>, dt_s: f64) {
        let Some(speed) = speed_mps.filter(|speed| speed.is_finite() && *speed >= 0.0) else {
            return;
        };
        let step = dt_s.max(0.0);
        let travelled = 0.5 * (self.previous_speed_mps + speed) * step;
        let distance = self.distance_m.unwrap_or(0.0) + travelled;
        self.distance_m = Some(distance);

        let climbed = travelled * sin_beta(grade_pct);
        let altitude = (self.altitude_m.unwrap_or(0.0) + climbed).max(0.0);
        self.altitude_m = Some(altitude);
        self.previous_speed_mps = speed;
    }

    /// Metres travelled, or `None` before a speed was ever reported.
    pub fn distance_m(&self) -> Option<f64> {
        self.distance_m
    }

    /// Metres above the start, or `None` before a speed was ever reported.
    pub fn altitude_m(&self) -> Option<f64> {
        self.altitude_m
    }
}

/// Sine of the road angle. The wire grades in percent; the physics uses a ratio.
fn sin_beta(grade_pct: Option<f64>) -> f64 {
    let ratio = grade_pct.unwrap_or(0.0) / 100.0;
    if !ratio.is_finite() {
        return 0.0;
    }
    ratio / (ratio * ratio + 1.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standing_start_integrates_with_the_trapezoid_rule() {
        let mut path = RidePath::new();
        for _ in 0..3 {
            path.advance(Some(10.0), None, 1.0);
        }

        // (0 + 10) / 2, then 10, then 10 metres.
        assert!((path.distance_m().unwrap() - 25.0).abs() < 1e-9);
        assert!((path.altitude_m().unwrap() - 0.0).abs() < 1e-9);
    }

    #[test]
    fn a_grade_routes_distance_into_altitude() {
        let mut path = RidePath::new();
        path.advance(Some(10.0), Some(4.0), 1.0);
        path.advance(Some(10.0), Some(4.0), 1.0);

        let climbed = 15.0 * sin_beta(Some(4.0));
        assert!((path.altitude_m().unwrap() - climbed).abs() < 1e-9);
        assert!((path.distance_m().unwrap() - 15.0).abs() < 1e-9);
    }

    #[test]
    fn a_missing_speed_does_not_move_the_odometer() {
        let mut path = RidePath::new();
        path.advance(Some(10.0), None, 1.0);
        path.advance(None, None, 1.0);

        assert!((path.distance_m().unwrap() - 5.0).abs() < 1e-9);
        assert!(path.altitude_m().is_some());
    }

    #[test]
    fn a_descent_never_reports_negative_altitude() {
        let mut path = RidePath::new();
        path.advance(Some(10.0), Some(-20.0), 10.0);

        assert_eq!(path.altitude_m(), Some(0.0));
    }

    #[test]
    fn reset_starts_the_next_ride_at_zero() {
        let mut path = RidePath::new();
        path.advance(Some(10.0), Some(4.0), 1.0);
        path.reset();

        assert_eq!(path.distance_m(), None);
        assert_eq!(path.altitude_m(), None);
    }
}
