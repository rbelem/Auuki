//! Intervals.icu provider: API-key auth, activity download and FIT upload.
//!
//! Auth is HTTP Basic with the literal username `API_KEY` and the athlete's key as the
//! password. The key never reaches a log: the client's `Debug` is redacted, and the HTTP
//! request redacts its authorization header.
//!
//! `upload_fit` reads the FIT from disk inside the call, immediately before building the
//! multipart body. That is the upload-race fix (commit dbe6bc8) at the provider seam: there
//! is no cached byte buffer a caller could hand in.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use auuki_protocol::{
    DownloadedActivity, PlanInterval, PlanMessage, PlanTarget, PlannedWorkout, PlannedWorkouts,
    SyncService, WorkoutPlan, WorkoutStepKind,
};
use serde::{Deserialize, Deserializer};

use crate::sync::error::SyncError;
use crate::sync::http::{
    basic_authorization, check_status, encode_component, multipart_body, parse_json, HttpRequest,
    HttpTransport, MultipartPart,
};

pub const API_BASE: &str = "https://intervals.icu/api/v1";
const AUTH_USERNAME: &str = "API_KEY";
const MULTIPART_BOUNDARY: &str = "auuki-fit-boundary-7MA4YWxkTrZu0gW";

/// Optional date window for [IntervalsClient::list_activities]. Values are `YYYY-MM-DD`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityQuery {
    pub oldest: Option<String>,
    pub newest: Option<String>,
}

impl ActivityQuery {
    fn suffix(&self) -> String {
        let mut parts = Vec::new();
        if let Some(oldest) = &self.oldest {
            parts.push(format!("oldest={}", encode_component(oldest)));
        }
        if let Some(newest) = &self.newest {
            parts.push(format!("newest={}", encode_component(newest)));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("?{}", parts.join("&"))
        }
    }
}

/// Optional date window for [IntervalsClient::planned_workouts]. Values are `YYYY-MM-DD`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlannedQuery {
    pub oldest: Option<String>,
    pub newest: Option<String>,
}

impl PlannedQuery {
    fn suffix(&self) -> String {
        let mut parts = Vec::new();
        if let Some(oldest) = &self.oldest {
            parts.push(format!("oldest={}", encode_component(oldest)));
        }
        if let Some(newest) = &self.newest {
            parts.push(format!("newest={}", encode_component(newest)));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("?{}", parts.join("&"))
        }
    }
}

/// One activity as the Intervals.icu activities endpoint reports it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct IntervalsActivity {
    #[serde(deserialize_with = "string_or_number")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "type")]
    pub activity_type: Option<String>,
    #[serde(default)]
    pub start_date_local: Option<String>,
    #[serde(default)]
    pub distance: Option<f64>,
    #[serde(default)]
    pub moving_time: Option<u64>,
    #[serde(default)]
    pub elapsed_time: Option<u64>,
    #[serde(default)]
    pub average_heartrate: Option<f64>,
    #[serde(default)]
    pub max_heartrate: Option<f64>,
}

impl IntervalsActivity {
    /// Project to the wire type the app surfaces to a ride.
    pub fn downloaded(&self) -> DownloadedActivity {
        DownloadedActivity {
            service: SyncService::IntervalsIcu,
            id: self.id.clone(),
            name: self.name.clone(),
            started_at: self.start_date_local.clone(),
            distance_m: self.distance,
            moving_time_s: self.moving_time,
            average_heart_rate_bpm: self.average_heartrate.map(round_bpm),
            max_heart_rate_bpm: self.max_heartrate.map(round_bpm),
        }
    }
}

fn round_bpm(value: f64) -> u32 {
    value.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// One event on the Intervals.icu calendar. Unknown fields are ignored, so a new provider
/// field never fails the parse.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct IntervalsEvent {
    #[serde(deserialize_with = "string_or_number")]
    pub id: String,
    #[serde(default)]
    pub start_date_local: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default, rename = "type")]
    pub event_type: Option<String>,
    #[serde(default)]
    pub moving_time: Option<u64>,
    #[serde(default)]
    pub duration: Option<u64>,
    /// Structured steps when the calendar entry was built from a workout.
    #[serde(default)]
    pub workout_doc: Option<IntervalsWorkoutDoc>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct IntervalsWorkoutDoc {
    #[serde(default)]
    pub steps: Vec<IntervalsWorkoutStep>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct IntervalsWorkoutStep {
    #[serde(default)]
    pub duration: Option<f64>,
    /// The provider's target shape is not stable enough to pin; accept a number or an object
    /// with `value` and `units`.
    #[serde(default)]
    pub power: Option<serde_json::Value>,
    #[serde(default)]
    pub text: Option<String>,
}

impl IntervalsEvent {
    /// Project the event to the wire row. The date is the first ten characters of the local
    /// start time, which is what the calendar shows.
    pub fn planned(&self) -> PlannedWorkout {
        let plan = self.plan();
        let duration_s = self
            .moving_time
            .or(self.duration)
            .map(|seconds| seconds as f64)
            .unwrap_or_else(|| {
                plan.intervals
                    .iter()
                    .map(|interval| interval.duration_s)
                    .sum()
            });
        PlannedWorkout {
            id: self.id.clone(),
            date: self
                .start_date_local
                .as_deref()
                .map(|value| value.get(..10).unwrap_or(value).to_owned())
                .unwrap_or_default(),
            name: self
                .name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Planned workout".to_owned()),
            category: self
                .category
                .clone()
                .or_else(|| self.event_type.clone())
                .unwrap_or_default(),
            duration_s,
            plan,
            selected: false,
        }
    }

    fn plan(&self) -> WorkoutPlan {
        let Some(doc) = &self.workout_doc else {
            return WorkoutPlan::default();
        };
        WorkoutPlan {
            intervals: doc.steps.iter().filter_map(step_interval).collect(),
        }
    }
}

fn step_interval(step: &IntervalsWorkoutStep) -> Option<PlanInterval> {
    let duration_s = step.duration?;
    let mut target = PlanTarget::default();
    if let Some(power) = &step.power {
        target = power_target(power);
    }
    let messages = step
        .text
        .clone()
        .filter(|text| !text.trim().is_empty())
        .map(|message| PlanMessage {
            offset_s: 0.0,
            duration_s: None,
            message,
        })
        .into_iter()
        .collect();
    Some(PlanInterval {
        duration_s,
        distance_m: None,
        kind: WorkoutStepKind::Steady,
        target,
        end_target: None,
        messages,
    })
}

fn power_target(power: &serde_json::Value) -> PlanTarget {
    let value = power
        .get("value")
        .and_then(serde_json::Value::as_f64)
        .or_else(|| power.as_f64());
    let units = power
        .get("units")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("%ftp");
    let mut target = PlanTarget::default();
    if let Some(value) = value {
        if units.contains("ftp") || units.contains('%') {
            target.ftp_percent = Some(value);
        } else if units.contains('w') {
            target.watts = u16::try_from(value.round() as i64).ok();
        }
    }
    target
}

/// Select at most one event for today. The first today event wins, matching the PWA's
/// break-after-first rule, so two workouts on one day never both look active.
pub fn select_today(planned: &mut PlannedWorkouts, today: &str) -> Option<String> {
    let mut selected = None;
    for workout in &mut planned.workouts {
        let chosen = selected.is_none() && workout.date == today;
        workout.selected = chosen;
        if chosen {
            selected = Some(workout.id.clone());
        }
    }
    planned.selected = selected.clone();
    selected
}

/// Recorded streams for one activity. Unknown stream names are preserved in `other` so a new
/// Intervals stream never fails the parse.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ActivityStreams {
    #[serde(default)]
    pub time: Vec<f64>,
    #[serde(default)]
    pub watts: Vec<f64>,
    #[serde(default)]
    pub heartrate: Vec<f64>,
    #[serde(default)]
    pub cadence: Vec<f64>,
    #[serde(default)]
    pub velocity_smooth: Vec<f64>,
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

/// The activity id the upload created.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct UploadedActivity {
    #[serde(deserialize_with = "string_or_number")]
    pub id: String,
}

pub struct IntervalsClient<T> {
    transport: T,
    athlete_id: String,
    api_key: String,
}

impl<T> IntervalsClient<T> {
    pub fn new(transport: T, athlete_id: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            transport,
            athlete_id: athlete_id.into(),
            api_key: api_key.into(),
        }
    }

    pub fn athlete_id(&self) -> &str {
        &self.athlete_id
    }

    fn authorize(&self, request: HttpRequest) -> HttpRequest {
        request.header(
            "Authorization",
            basic_authorization(AUTH_USERNAME, &self.api_key),
        )
    }
}

impl<T: HttpTransport> IntervalsClient<T> {
    /// GET the athlete's activities, newest first as the service returns them.
    pub fn list_activities(
        &self,
        query: &ActivityQuery,
    ) -> Result<Vec<IntervalsActivity>, SyncError> {
        let url = format!(
            "{API_BASE}/athlete/{}/activities{}",
            encode_component(&self.athlete_id),
            query.suffix()
        );
        let response = self.transport.send(self.authorize(HttpRequest::get(url)))?;
        check_status(&response)?;
        parse_json(&response.body)
    }

    /// GET the athlete's calendar events in a date window.
    pub fn planned_workouts(&self, query: &PlannedQuery) -> Result<Vec<IntervalsEvent>, SyncError> {
        let url = format!(
            "{API_BASE}/athlete/{}/events{}",
            encode_component(&self.athlete_id),
            query.suffix()
        );
        let response = self.transport.send(self.authorize(HttpRequest::get(url)))?;
        check_status(&response)?;
        parse_json(&response.body)
    }

    /// GET one activity's recorded streams (watts, heart rate, cadence, time).
    pub fn activity_streams(&self, activity_id: &str) -> Result<ActivityStreams, SyncError> {
        let url = format!(
            "{API_BASE}/activity/{}/streams.json",
            encode_component(activity_id)
        );
        let response = self.transport.send(self.authorize(HttpRequest::get(url)))?;
        check_status(&response)?;
        parse_json(&response.body)
    }

    /// Upload the FIT currently on disk at `path`.
    ///
    /// The read happens here, not at a caller's earlier "begin" step, so a ride edited
    /// between the two is still sent as it exists at upload time.
    pub fn upload_fit(&self, path: &Path) -> Result<UploadedActivity, SyncError> {
        let bytes = std::fs::read(path).map_err(|error| SyncError::FitRead {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("activity.fit");
        let parts = [MultipartPart::file(
            "file",
            filename,
            "application/octet-stream",
            bytes,
        )];
        let body = multipart_body(MULTIPART_BOUNDARY, &parts);
        let url = format!(
            "{API_BASE}/athlete/{}/activities",
            encode_component(&self.athlete_id)
        );
        let request = HttpRequest::post(url)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}"),
            )
            .body(body);
        let response = self.transport.send(self.authorize(request))?;
        check_status(&response)?;
        parse_uploaded(&response.body)
    }
}

impl<T> fmt::Debug for IntervalsClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IntervalsClient")
            .field("athlete_id", &self.athlete_id)
            .field("api_key", &"<redacted>")
            .finish()
    }
}

fn parse_uploaded(bytes: &[u8]) -> Result<UploadedActivity, SyncError> {
    if let Ok(activity) = serde_json::from_slice::<UploadedActivity>(bytes) {
        return Ok(activity);
    }
    if let Ok(mut list) = serde_json::from_slice::<Vec<UploadedActivity>>(bytes) {
        if let Some(activity) = list.pop() {
            return Ok(activity);
        }
    }
    Err(SyncError::MalformedResponse {
        message: "upload response has no activity id".to_owned(),
    })
}

/// Intervals.icu ids are strings today, but accept a number so a shape change is not a panic.
fn string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    struct IdVisitor;

    impl serde::de::Visitor<'_> for IdVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a string or numeric activity id")
        }

        fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<String, E> {
            Ok(value.to_owned())
        }

        fn visit_string<E: serde::de::Error>(self, value: String) -> Result<String, E> {
            Ok(value)
        }

        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<String, E> {
            Ok(value.to_string())
        }

        fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<String, E> {
            Ok(value.to_string())
        }
    }

    deserializer.deserialize_any(IdVisitor)
}
