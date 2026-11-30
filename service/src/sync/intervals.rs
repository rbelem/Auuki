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

use auuki_protocol::{DownloadedActivity, SyncService};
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
