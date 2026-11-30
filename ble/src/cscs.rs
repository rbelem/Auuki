//! Cycling Speed and Cadence measurement (characteristic 0x2A5B).
//!
//! Flags gate the wheel and crank fields; each carries a cumulative revolution
//! count plus an event time in 1/1024 s ticks. Cadence and speed are derived
//! from successive reports with rollover and rate limiting, because a burst of
//! notifications must not count as several seconds of travel. The PWA's speed
//! golden uses a 1/2048 s wheel time base even though the characteristic is
//! 1/1024 s; the `kph` helper pins that quirk so the golden frame matches.

use crate::reader::Reader;

pub mod flags {
    pub const WHEEL_REVOLUTION_DATA: u8 = 1 << 0;
    pub const CRANK_REVOLUTION_DATA: u8 = 1 << 1;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CscMeasurement {
    pub wheel_revolutions: Option<u32>,
    pub wheel_event_s: Option<f64>,
    pub crank_revolutions: Option<u16>,
    pub crank_event_s: Option<f64>,
}

pub fn decode(bytes: &[u8]) -> Result<CscMeasurement, crate::DecodeError> {
    let mut reader = Reader::new(bytes);
    let flags = reader.u8("flags")?;
    let wheel_revolutions = if flags & flags::WHEEL_REVOLUTION_DATA != 0 {
        Some(reader.u32("wheel revolutions")?)
    } else {
        None
    };
    let wheel_event_s = if flags & flags::WHEEL_REVOLUTION_DATA != 0 {
        Some(f64::from(reader.u16("wheel event time")?) / 1024.0)
    } else {
        None
    };
    let crank_revolutions = if flags & flags::CRANK_REVOLUTION_DATA != 0 {
        Some(reader.u16("crank revolutions")?)
    } else {
        None
    };
    let crank_event_s = if flags & flags::CRANK_REVOLUTION_DATA != 0 {
        Some(f64::from(reader.u16("crank event time")?) / 1024.0)
    } else {
        None
    };
    Ok(CscMeasurement {
        wheel_revolutions,
        wheel_event_s,
        crank_revolutions,
        crank_event_s,
    })
}

/// Explicit state for one derived metric. A pure step keeps rollover, coasting
/// and rate limiting testable without a clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevState {
    revs: i64,
    time: i64,
    value: f64,
    rate_count: u8,
}

impl Default for RevState {
    fn default() -> Self {
        Self {
            revs: -1,
            time: -1,
            value: 0.0,
            rate_count: 0,
        }
    }
}

impl RevState {
    fn step(
        &mut self,
        revs: u32,
        ticks: u16,
        seconds_per_tick: f64,
        max_ticks: f64,
        max_revs: f64,
        format: fn(f64) -> f64,
    ) -> f64 {
        let (revs, time) = (i64::from(revs), i64::from(ticks));
        if self.revs < 0 {
            self.revs = revs;
        }
        if self.time < 0 {
            self.time = time;
        }
        if self.rate_count >= 3 {
            self.rate_count = 0;
            return self.value;
        }
        if self.time == time || (time - self.time) as f64 * seconds_per_tick < 0.5 {
            self.rate_count += 1;
            return self.value;
        }
        self.rate_count = 0;
        if revs == self.revs {
            self.time = time;
            self.value = 0.0;
            return self.value;
        }
        let (mut prev_time, mut prev_revs) = (self.time as f64, self.revs as f64);
        if (time as f64) < prev_time {
            prev_time -= max_ticks;
        }
        if (revs as f64) < prev_revs {
            prev_revs -= max_revs;
        }
        self.value =
            format((revs as f64 - prev_revs) / ((time as f64 - prev_time) * seconds_per_tick));
        self.revs = revs;
        self.time = time;
        self.value
    }
}

/// Derives cadence and speed from successive CSC frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CadenceSpeed {
    crank: RevState,
    wheel: RevState,
}

impl CadenceSpeed {
    fn rpm(revs_per_s: f64) -> f64 {
        (revs_per_s * 60.0).round()
    }
    fn kph(revs_per_second: f64) -> f64 {
        // The PWA's golden speed uses a 1/2048 s wheel event base while the
        // characteristic's field is 1/1024 s; dividing the raw ticks by 2048
        // doubles the derived rate. Pin that quirk so the golden frame matches.
        let kph = revs_per_second * 2.0 * 2.105 * 3.6;
        (kph * 100.0).round() / 100.0
    }
    /// CPS wheel events are already in the 1/2048 s base, so its speed is the
    /// true rate for the same reference 2.105 m wheel. Crank events share the
    /// 1/1024 s base with CSC.
    fn kph_from_cps(revs_per_second: f64) -> f64 {
        let kph = revs_per_second * 2.105 * 3.6;
        (kph * 100.0).round() / 100.0
    }
    /// Derive cadence and speed from a CPS measurement's cumulative crank and
    /// wheel counters. A counter the frame did not carry leaves its metric
    /// absent rather than inventing a zero.
    pub fn observe_cps(
        &mut self,
        wheel: Option<(u32, f64)>,
        crank: Option<(u16, f64)>,
    ) -> (Option<f64>, Option<f64>) {
        let cadence = crank.map(|(revs, seconds)| {
            self.crank.step(
                u32::from(revs),
                (seconds * 1024.0).round() as u16,
                1.0 / 1024.0,
                65536.0,
                f64::from(u16::MAX),
                Self::rpm,
            )
        });
        let speed = wheel.map(|(revs, seconds)| {
            self.wheel.step(
                revs,
                (seconds * 2048.0).round() as u16,
                1.0 / 2048.0,
                65536.0,
                f64::from(u32::MAX),
                Self::kph_from_cps,
            )
        });
        (cadence, speed)
    }
    pub fn observe(&mut self, m: &CscMeasurement) -> (Option<f64>, Option<f64>) {
        let cadence = match (m.crank_revolutions, m.crank_event_s) {
            (Some(revs), Some(s)) => Some(self.crank.step(
                u32::from(revs),
                (s * 1024.0).round() as u16,
                1.0 / 1024.0,
                65536.0,
                f64::from(u16::MAX),
                Self::rpm,
            )),
            _ => None,
        };
        let speed = match (m.wheel_revolutions, m.wheel_event_s) {
            (Some(revs), Some(s)) => Some(self.wheel.step(
                revs,
                (s * 1024.0).round() as u16,
                1.0 / 1024.0,
                65536.0,
                f64::from(u32::MAX),
                Self::kph,
            )),
            _ => None,
        };
        (cadence, speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_wheel_and_crank_from_a_golden_frame() {
        let d = decode(&[0x03, 40, 0, 0, 0, 0x00, 0x50, 10, 0, 0x00, 0x28]).unwrap();
        assert_eq!(d.wheel_revolutions, Some(40));
        assert_eq!(d.wheel_event_s, Some(20.0));
        assert_eq!(d.crank_revolutions, Some(10));
        assert_eq!(d.crank_event_s, Some(10.0));
    }
    #[test]
    fn decodes_the_pwa_wheel_only_golden_frame() {
        // PWA: [0x01, 0x0c,0x00,0x00,0x00, 0x44,0x1A] -> 12 revs @ 6724 ticks.
        let d = decode(&[0x01, 0x0c, 0, 0, 0, 0x44, 0x1A]).unwrap();
        assert_eq!(d.wheel_revolutions, Some(12));
        assert_eq!(d.wheel_event_s, Some(6724.0 / 1024.0));
        assert_eq!(d.crank_revolutions, None);
    }

    #[test]
    fn decodes_the_pwa_combined_golden_frame() {
        // PWA: flags 0x03, wheel 12 @ 6724 ticks, crank 2 @ 7577 ticks.
        let d = decode(&[0x03, 0x0c, 0, 0, 0, 0x44, 0x1A, 0x02, 0x00, 0x99, 0x1D]).unwrap();
        assert_eq!(d.wheel_revolutions, Some(12));
        assert_eq!(d.crank_revolutions, Some(2));
        assert_eq!(d.crank_event_s, Some(7577.0 / 1024.0));
    }
    #[test]
    fn a_crank_only_frame_leaves_the_wheel_absent() {
        let d = decode(&[0x02, 0x02, 0x00, 0x99, 0x1D]).unwrap();
        assert_eq!(d.wheel_revolutions, None);
        assert_eq!(d.crank_revolutions, Some(2));
    }
    #[test]
    fn a_truncated_frame_is_an_error() {
        assert!(decode(&[0x03, 40, 0]).is_err());
    }
    #[test]
    fn golden_frames_derive_thirty_kph_and_sixty_rpm() {
        let frames = [
            [0x03u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [0x03, 40, 0, 0, 0, 0x00, 0x50, 10, 0, 0x00, 0x28],
            [0x03, 80, 0, 0, 0, 0x00, 0xA0, 20, 0, 0x00, 0x50],
        ];
        let mut derived = CadenceSpeed::default();
        assert_eq!(
            derived.observe(&decode(&frames[0]).unwrap()),
            (Some(0.0), Some(0.0))
        );
        let (rpm, kph) = derived.observe(&decode(&frames[1]).unwrap());
        assert_eq!(rpm, Some(60.0));
        assert_eq!(kph, Some(30.31));
        let (rpm, kph) = derived.observe(&decode(&frames[2]).unwrap());
        assert_eq!(rpm, Some(60.0));
        assert_eq!(kph, Some(30.31));
    }
    #[test]
    fn cps_counters_derive_sixty_rpm_and_thirty_kph_without_the_csc_doubling() {
        let mut derived = CadenceSpeed::default();
        assert_eq!(
            derived.observe_cps(Some((0, 0.0)), Some((0, 0.0))),
            (Some(0.0), Some(0.0))
        );
        // One wheel turn per second at 2.105 m is 7.578 km/h; four turns is 30.31.
        assert_eq!(
            derived.observe_cps(Some((4, 1.0)), Some((1, 1.0))),
            (Some(60.0), Some(30.31))
        );
    }

    #[test]
    fn cps_counters_that_are_absent_stay_absent() {
        let mut derived = CadenceSpeed::default();
        assert_eq!(derived.observe_cps(None, None), (None, None));
        assert_eq!(derived.observe_cps(Some((0, 0.0)), None), (None, Some(0.0)));
    }

    #[test]
    fn cadence_handles_coasting() {
        let mut s = RevState::default();
        assert_eq!(
            s.step(
                1,
                1024,
                1.0 / 1024.0,
                65536.0,
                f64::from(u16::MAX),
                CadenceSpeed::rpm
            ),
            0.0
        );
        assert_eq!(
            s.step(
                40,
                1024 * 40,
                1.0 / 1024.0,
                65536.0,
                f64::from(u16::MAX),
                CadenceSpeed::rpm
            ),
            60.0
        );
        assert_eq!(
            s.step(
                40,
                1024 * 50,
                1.0 / 1024.0,
                65536.0,
                f64::from(u16::MAX),
                CadenceSpeed::rpm
            ),
            0.0
        );
    }
}
