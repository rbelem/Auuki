//! The derived ride view: distance, slope, gear, interval time and statistics.
//!
//! The core owns the values. This module writes them onto a metrics sample so the
//! live event, the snapshot and the FIT sample cannot disagree.

use auuki_protocol::{Metrics, Target};

use crate::rpc::ServiceEventBody;

use super::Core;

impl Core {
    /// Fill the fields the service derives rather than a sensor.
    pub(super) fn decorate(&self, metrics: &mut Metrics) {
        metrics.distance_km = self.path.distance_m().map(|metres| metres / 1000.0);
        metrics.slope_pct = self.active_slope();
        metrics.gear = match self.control.target {
            Some(Target::VirtualGear { gear }) => Some(gear),
            _ => None,
        };
        metrics.interval_s = (self.elapsed_s - self.interval_started_s).max(0.0);
        metrics.target_ftp_percent = self.target_ftp_percent();
        self.stats.decorate(metrics, self.elapsed_s);
    }

    /// The active slope in percent, only while a SIM target is held.
    pub(super) fn active_slope(&self) -> Option<f64> {
        match self.control.target {
            Some(Target::Sim { grade_pct }) => Some(f64::from(grade_pct)),
            _ => None,
        }
    }

    /// The ERG target as a fraction of the document's FTP.
    fn target_ftp_percent(&self) -> Option<f64> {
        let ftp = self.settings.ftp_watts;
        match self.control.target {
            Some(Target::Erg { watts }) if ftp > 0 => {
                Some(f64::from(watts) / f64::from(ftp) * 100.0)
            }
            _ => None,
        }
    }

    /// Reset the derived ride state at the start of a fresh recording. The FIT
    /// recorder opens separately; this is the odometer and the statistics.
    pub(super) fn begin_ride(&mut self) {
        self.path.reset();
        self.stats.reset();
        self.series.clear();
        self.laps.clear();
        self.interval_started_s = 0.0;
        self.lap_started_s = 0.0;
    }

    /// Close the open lap's statistics. The FIT recorder closes its own lap in
    /// parallel; publishing an event is what a view needs, and the summary also
    /// joins the snapshot behind it.
    pub(super) fn close_lap(&mut self, publish: bool) {
        let elapsed = (self.elapsed_s - self.lap_started_s).max(0.0);
        if elapsed <= 0.0 {
            self.lap_started_s = self.elapsed_s;
            return;
        }
        let index = self.laps.len() as u16;
        let summary = self.stats.close_lap(index, elapsed);
        self.laps.push(summary);
        self.lap_started_s = self.elapsed_s;
        if publish {
            self.publish(ServiceEventBody::Lap(summary));
        }
    }
}
