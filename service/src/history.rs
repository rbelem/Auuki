//! Recorded-ride history: the on-disk index and the report summary.
//!
//! A finished FIT file lands in the activity directory under a unique name. This module
//! turns the encoded activity into the wire summary, keeps the index beside the files, and
//! reads it back on startup. The store is pure file I/O on the core thread; no view touches
//! the directory.

use std::path::{Path, PathBuf};

use auuki_fit::{Activity, RecordSample};
use auuki_protocol::{ActivityHistory, ActivitySummary, LapSummary, POWER_ZONE_COUNT};

/// The index file, beside the `.fit` files it describes.
pub const INDEX_FILE: &str = "activities.json";

/// Thresholds from the PWA's seven power zones, as a fraction of FTP.
const ZONE_THRESHOLDS: [f64; POWER_ZONE_COUNT - 1] = [0.54, 0.75, 0.87, 0.94, 1.05, 1.20];

/// The recorded rides on disk. A corrupt index or a missing FIT is an error message, not a
/// reason to hide the rows that still load.
#[derive(Clone, Debug, Default)]
pub struct ActivityStore {
    dir: Option<PathBuf>,
    entries: Vec<ActivitySummary>,
    error: Option<String>,
}

impl ActivityStore {
    /// Read the index under `dir`, creating the directory when it is missing. A missing
    /// directory or index is an empty history, never a startup failure.
    pub fn load(dir: Option<PathBuf>) -> Self {
        let Some(dir) = dir else {
            return Self::default();
        };
        let _ = std::fs::create_dir_all(&dir);
        let mut store = Self {
            dir: Some(dir),
            entries: Vec::new(),
            error: None,
        };
        let path = store.index_path();
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<Vec<ActivitySummary>>(&bytes) {
                Ok(mut entries) => {
                    store.sort(&mut entries);
                    store.entries = entries;
                }
                Err(error) => {
                    store.error = Some(format!("activity index is unreadable: {error}"));
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                store.error = Some(format!("activity index could not be read: {error}"));
            }
        }
        store.report_missing_fits();
        store
    }

    /// The wire view: rows newest first, plus the last load or delete problem.
    pub fn history(&self) -> ActivityHistory {
        ActivityHistory {
            activities: self.entries.clone(),
            error: self.error.clone(),
        }
    }

    pub fn find(&self, id: &str) -> Option<&ActivitySummary> {
        self.entries.iter().find(|activity| activity.id == id)
    }

    /// Append a summary, newest first, and rewrite the index. A write failure is reported
    /// but does not drop the in-memory row.
    pub fn insert(&mut self, summary: ActivitySummary) {
        self.entries.push(summary);
        let mut entries = std::mem::take(&mut self.entries);
        self.sort(&mut entries);
        self.entries = entries;
        self.persist();
    }

    /// Drop a row and rewrite the index. The caller removes the FIT file.
    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|activity| activity.id != id);
        self.persist();
    }

    pub fn set_error(&mut self, error: String) {
        self.error = Some(error);
    }

    fn sort(&self, entries: &mut [ActivitySummary]) {
        entries.sort_by(|a, b| {
            b.started_unix
                .cmp(&a.started_unix)
                .then_with(|| b.id.cmp(&a.id))
        });
    }

    fn index_path(&self) -> PathBuf {
        self.dir
            .as_ref()
            .map(|dir| dir.join(INDEX_FILE))
            .unwrap_or_else(|| PathBuf::from(INDEX_FILE))
    }

    fn persist(&mut self) {
        let Some(dir) = &self.dir else {
            return;
        };
        let _ = std::fs::create_dir_all(dir);
        let bytes = match serde_json::to_vec_pretty(&self.entries) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.error = Some(format!("activity index could not be encoded: {error}"));
                return;
            }
        };
        let path = self.index_path();
        let temp = path.with_extension("tmp");
        if let Err(error) = std::fs::write(&temp, bytes).and_then(|_| std::fs::rename(&temp, &path))
        {
            self.error = Some(format!("activity index could not be written: {error}"));
        }
    }

    fn report_missing_fits(&mut self) {
        let missing: Vec<String> = self
            .entries
            .iter()
            .filter(|activity| activity.fit.as_ref().is_some_and(|path| !path.exists()))
            .map(|activity| activity.name.clone())
            .collect();
        if !missing.is_empty() {
            self.error = Some(format!(
                "the FIT file is missing for {}; the summary is still shown",
                missing.join(", ")
            ));
        }
    }
}

/// Build the list row and report payload from a finished activity. The id and name are
/// supplied by the core so the file stem and the display name agree.
pub fn summarize(
    activity: &Activity,
    ftp_watts: u16,
    id: String,
    name: String,
    fit: Option<PathBuf>,
) -> ActivitySummary {
    let summary = activity.summary();
    let samples = !activity.samples().is_empty();
    ActivitySummary {
        id,
        name,
        started_at: civil_date_time(activity.start().unix()),
        started_unix: activity.start().unix(),
        duration_s: f64::from(summary.timer),
        distance_m: summary.distance.unwrap_or(0.0),
        average_power_watts: samples.then_some(i32::from(summary.avg_power)),
        max_power_watts: samples.then_some(i32::from(summary.max_power)),
        average_heart_rate_bpm: summary.avg_heart_rate.map(u32::from),
        max_heart_rate_bpm: summary.max_heart_rate.map(u32::from),
        laps: lap_summaries(activity),
        power_zones_s: power_zone_seconds(activity.samples(), ftp_watts),
        fit,
    }
}

fn lap_summaries(activity: &Activity) -> Vec<LapSummary> {
    activity
        .laps()
        .iter()
        .enumerate()
        .map(|(index, lap)| {
            let samples: Vec<&RecordSample> = activity
                .samples()
                .iter()
                .filter(|sample| sample.at >= lap.start && sample.at < lap.end)
                .collect();
            LapSummary {
                index: index as u16,
                elapsed_s: f64::from(lap.elapsed()),
                power_avg_watts: mean_power(&samples),
                power_max_watts: max_power(&samples),
                heart_rate_avg_bpm: mean_u8(samples.iter().map(|sample| sample.sample.heart_rate)),
                heart_rate_max_bpm: max_u8(samples.iter().map(|sample| sample.sample.heart_rate)),
                cadence_avg_rpm: mean_u8(samples.iter().map(|sample| sample.sample.cadence)),
                cadence_max_rpm: max_u8(samples.iter().map(|sample| sample.sample.cadence)),
            }
        })
        .collect()
}

fn mean_power(samples: &[&RecordSample]) -> Option<i32> {
    (!samples.is_empty()).then(|| {
        let sum: u64 = samples
            .iter()
            .map(|sample| u64::from(sample.sample.power))
            .sum();
        (sum / samples.len() as u64) as i32
    })
}

fn max_power(samples: &[&RecordSample]) -> Option<i32> {
    samples
        .iter()
        .map(|sample| i32::from(sample.sample.power))
        .max()
}

fn mean_u8(values: impl Iterator<Item = Option<u8>>) -> Option<u32> {
    let values: Vec<u32> = values.flatten().map(u32::from).collect();
    (!values.is_empty()).then(|| values.iter().sum::<u32>() / values.len() as u32)
}

fn max_u8(values: impl Iterator<Item = Option<u8>>) -> Option<u32> {
    values.flatten().map(u32::from).max()
}

/// Seconds in each power zone. One recorded second is one second in its zone, so the
/// histogram sums to the recorded sample time.
pub fn power_zone_seconds(samples: &[RecordSample], ftp_watts: u16) -> Vec<f64> {
    let mut zones = vec![0.0; POWER_ZONE_COUNT];
    for sample in samples {
        zones[zone_index(sample.sample.power, ftp_watts)] += 1.0;
    }
    zones
}

/// The PWA's zone index for a wattage. Without an FTP every sample lands in zone one; the
/// report then says the zones are not configured rather than inventing thresholds.
pub fn zone_index(power: u16, ftp_watts: u16) -> usize {
    if ftp_watts == 0 {
        return 0;
    }
    let power = f64::from(power);
    let ftp = f64::from(ftp_watts);
    ZONE_THRESHOLDS
        .iter()
        .position(|threshold| power < ftp * threshold)
        .unwrap_or(POWER_ZONE_COUNT - 1)
}

/// The UTC calendar date, `YYYY-MM-DD`.
pub fn civil_date(unix: i64) -> String {
    let (year, month, day) = civil_from_days(unix.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

/// The UTC display timestamp, `YYYY-MM-DD HH:MM`.
pub fn civil_date_time(unix: i64) -> String {
    let secs = unix.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}",
        civil_date(unix),
        secs / 3_600,
        (secs % 3_600) / 60
    )
}

/// Howard Hinnant's civil_from_days: days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

/// A file stem that cannot collide with an existing file in `dir`.
pub fn unique_activity_id(dir: &Path, unix: i64) -> String {
    let base = format!("activity-{unix}");
    if !dir.join(format!("{base}.fit")).exists() {
        return base;
    }
    let mut suffix = 2;
    loop {
        let id = format!("{base}-{suffix}");
        if !dir.join(format!("{id}.fit")).exists() {
            return id;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_cover_epoch_and_leap_day() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(86_400), "1970-01-02");
        assert_eq!(civil_date_time(0), "1970-01-01 00:00");
        assert_eq!(civil_date(951_782_400), "2000-02-29");
    }

    #[test]
    fn zones_match_the_pwa_thresholds() {
        assert_eq!(zone_index(100, 200), 0);
        assert_eq!(zone_index(150, 200), 2, "the threshold is exclusive");
        assert_eq!(zone_index(200, 200), 4);
        assert_eq!(zone_index(300, 200), 6);
        assert_eq!(zone_index(250, 0), 0, "no FTP means no invented zones");
    }
}
