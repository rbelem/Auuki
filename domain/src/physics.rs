//! Cycling resistance model, ported from `src/physics.js`.
//!
//! The port covers the two functions the Jest suite exercises:
//! [`Model::power_to_max_speed`] and [`Model::virtual_speed`]. The browser file
//! also has `virtualSpeedCF` and `trainerSpeed`; they feed the ride simulation
//! in `src/models/models.js` and are left for the service slice that owns the
//! simulation clock.
//!
//! All inputs are SI: watts, metres per second, kilograms, metres, seconds.

use std::f64::consts::PI;

const GRAVITY: f64 = 9.80665;
const EPSILON: f64 = 1e-8;

#[derive(Debug, Clone, Copy)]
pub struct ModelConfig {
    pub mass: f64,
    pub wheel_circumference: f64,
    pub crr: f64,
    pub rho: f64,
    pub cda: f64,
    pub drafting_factor: f64,
    pub spoke_drag: bool,
    pub bearing_loss: bool,
    pub wheel_inertia: bool,
    pub dynamic_crr: bool,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            mass: 85.0,
            wheel_circumference: 2105.0,
            crr: 0.004,
            rho: 1.275,
            cda: 0.4,
            drafting_factor: 1.0,
            spoke_drag: false,
            bearing_loss: false,
            wheel_inertia: false,
            dynamic_crr: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Model {
    config: ModelConfig,
    wheel_inertia: f64,
    spoke_drag: f64,
    c1_bearing_loss: f64,
    c2_bearing_loss: f64,
    crv: f64,
}

impl Model {
    pub fn new(config: ModelConfig) -> Self {
        let wheel_inertia = if config.wheel_inertia {
            let radius = config.wheel_circumference / (2000.0 * PI);
            0.14 / (radius * radius)
        } else {
            0.0
        };

        Self {
            wheel_inertia,
            spoke_drag: if config.spoke_drag { 0.0044 } else { 0.0 },
            c1_bearing_loss: if config.bearing_loss { 0.091 } else { 0.0 },
            c2_bearing_loss: if config.bearing_loss { 0.0087 } else { 0.0 },
            crv: if config.dynamic_crr { 0.1 } else { 0.0 },
            config,
        }
    }

    /// Highest steady speed in metres per second for a given power.
    ///
    /// Returns `None` when the cubic has no real root. `drivetrain_loss` is a
    /// per-call input, matching the browser model, which ignores the model-level
    /// default here.
    pub fn power_to_max_speed(&self, query: PowerQuery) -> Option<f64> {
        let mass = query.mass.unwrap_or(self.config.mass);
        let slope = query.slope.unwrap_or(0.0);
        let wind_speed = query.wind_speed.unwrap_or(0.0);
        let acceleration = query.acceleration.unwrap_or(0.0);
        let drivetrain_loss = query.drivetrain_loss.unwrap_or(0.0);

        let cos_beta = cos_beta(slope);
        let sin_beta = sin_beta(slope, cos_beta);

        let c1_ke = (mass + self.wheel_inertia) * acceleration;
        let c1_grav = GRAVITY * mass * sin_beta;
        let c1_roll = GRAVITY * mass * self.config.crr * cos_beta;
        let c1_air =
            0.5 * (self.config.cda + self.spoke_drag) * self.config.rho * wind_speed.powi(2);

        let c2_air = (self.config.cda + self.spoke_drag) * self.config.rho * wind_speed;
        let c2_dynamic_crr = self.crv * cos_beta;
        let c3_air = 0.5 * (self.config.cda + self.spoke_drag) * self.config.rho;

        let c0 = -query.power * (1.0 - drivetrain_loss);
        let c1 = c1_grav + c1_roll + c1_air + self.c1_bearing_loss + c1_ke;
        let c2 = c2_air + self.c2_bearing_loss + c2_dynamic_crr;
        let c3 = c3_air;

        select_root(&cubic_roots(c3, c2, c1, c0))
    }

    /// Advance the virtual speed by one time step.
    ///
    /// `speed` in the query is the previous speed; `distance` and `altitude`
    /// carry the running totals the caller keeps.
    pub fn virtual_speed(&self, query: SpeedQuery) -> SpeedState {
        let mass = query.mass.unwrap_or(self.config.mass);
        let slope = query.slope.unwrap_or(0.0);
        let wind_speed = query.wind_speed.unwrap_or(0.0);
        let drivetrain_loss = query.drivetrain_loss.unwrap_or(0.0);
        let drafting_factor = query.drafting_factor.unwrap_or(self.config.drafting_factor);
        let dt = query.dt.unwrap_or(1.0);
        let speed_previous = query.speed.unwrap_or(0.0);
        let mut distance = query.distance.unwrap_or(0.0);
        let mut altitude = query.altitude.unwrap_or(0.0);

        let cos_beta = cos_beta(slope);
        let sin_beta = sin_beta(slope, cos_beta);

        let gravitational = GRAVITY * mass * sin_beta;
        let rolling =
            GRAVITY * mass * cos_beta * self.config.crr + speed_previous * self.crv * cos_beta;
        let wind = 0.5
            * self.config.rho
            * (self.config.cda + self.spoke_drag)
            * (speed_previous + wind_speed).powi(2)
            * drafting_factor;
        let bearing = if self.config.bearing_loss {
            0.091 + 0.0087 * speed_previous
        } else {
            0.0
        };

        let total_resistance = gravitational + rolling + wind + bearing;
        let power_steady_state = total_resistance * speed_previous;
        let power_kinetic = query.power * (1.0 - drivetrain_loss) - power_steady_state;

        let mut speed = (speed_previous.powi(2)
            + 2.0 * power_kinetic * dt / (mass + self.wheel_inertia))
            .sqrt();
        if speed < 0.0 || speed.is_nan() {
            speed = 0.0;
        }

        let acceleration = (speed - speed_previous) / dt;
        let delta_distance = speed * dt;
        let delta_altitude = delta_distance * sin_beta;
        distance += delta_distance;
        altitude += delta_altitude;
        if altitude < 0.0 {
            altitude = 0.0;
        }

        SpeedState {
            acceleration,
            speed,
            distance,
            altitude,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PowerQuery {
    pub power: f64,
    pub slope: Option<f64>,
    pub mass: Option<f64>,
    pub wind_speed: Option<f64>,
    pub acceleration: Option<f64>,
    pub drivetrain_loss: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SpeedQuery {
    pub power: f64,
    pub slope: Option<f64>,
    pub mass: Option<f64>,
    pub wind_speed: Option<f64>,
    pub drivetrain_loss: Option<f64>,
    pub drafting_factor: Option<f64>,
    pub dt: Option<f64>,
    pub speed: Option<f64>,
    pub distance: Option<f64>,
    pub altitude: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpeedState {
    pub acceleration: f64,
    pub speed: f64,
    pub distance: f64,
    pub altitude: f64,
}

fn cos_beta(slope: f64) -> f64 {
    1.0 / (slope * slope + 1.0).sqrt()
}

fn sin_beta(slope: f64, cos_beta: f64) -> f64 {
    slope * cos_beta
}

fn select_root(roots: &[f64]) -> Option<f64> {
    let mut velocity = *roots.first()?;
    for &root in roots {
        if velocity > 0.0 {
            if root > 0.0 && root < velocity {
                velocity = root;
            }
        } else if root > velocity {
            velocity = root;
        }
    }
    Some(velocity)
}

/// Real roots of `a x^3 + b x^2 + c x + d`, the analytic solver from the
/// browser file.
fn cubic_roots(a: f64, b: f64, c: f64, d: f64) -> Vec<f64> {
    if a.abs() < EPSILON {
        let (a, b, c) = (b, c, d);
        if a.abs() < EPSILON {
            let (a, b) = (b, c);
            if a.abs() < EPSILON {
                return Vec::new();
            }
            return vec![-b / a];
        }

        let discriminant = b * b - 4.0 * a * c;
        if discriminant.abs() < EPSILON {
            return vec![-b / (2.0 * a)];
        }
        if discriminant > 0.0 {
            let root = discriminant.sqrt();
            return vec![(-b + root) / (2.0 * a), (-b - root) / (2.0 * a)];
        }
        return Vec::new();
    }

    let p = (3.0 * a * c - b * b) / (3.0 * a * a);
    let q = (2.0 * b * b * b - 9.0 * a * b * c + 27.0 * a * a * d) / (27.0 * a * a * a);

    let mut roots = if p.abs() < EPSILON {
        vec![(-q).cbrt()]
    } else if q.abs() < EPSILON {
        let mut roots = vec![0.0];
        if p < 0.0 {
            roots.push((-p).sqrt());
            roots.push(-(-p).sqrt());
        }
        roots
    } else {
        let discriminant = q * q / 4.0 + p * p * p / 27.0;
        if discriminant.abs() < EPSILON {
            vec![-1.5 * q / p, 3.0 * q / p]
        } else if discriminant > 0.0 {
            let u = (-q / 2.0 - discriminant.sqrt()).cbrt();
            vec![u - p / (3.0 * u)]
        } else {
            let u = 2.0 * (-p / 3.0).sqrt();
            let t = (3.0 * q / p / u).acos() / 3.0;
            let k = 2.0 * PI / 3.0;
            vec![u * t.cos(), u * (t - k).cos(), u * (t - 2.0 * k).cos()]
        }
    };

    let shift = b / (3.0 * a);
    for root in &mut roots {
        *root -= shift;
    }
    roots
}
