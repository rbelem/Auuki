//! FIT course decoding and the distance-to-grade profile.
//!
//! A course file carries one record message per point, with the distance from the
//! start and the altitude. This module turns those points into a stable grade
//! profile using the same Ramer-Douglas-Peucker simplification as the PWA
//! (`src/fit/local-course.js`): simplify the distance/altitude line first, then
//! take one grade per simplified run. Without that step every GPS wobble becomes a
//! trainer grade spike.
//!
//! Pure: the service hands in the file bytes and reads a [Course] back.

use crate::decode::{decode, DecodeError};
use crate::messages::{GLOBAL_COURSE, GLOBAL_RECORD};

/// Simplification tolerance in metres of altitude, matching the PWA's 0.5.
const SIMPLIFY_TOLERANCE_M: f64 = 0.5;
/// The trainer's simulation range. A course cannot command more than this.
const MIN_GRADE_PCT: f64 = -40.0;
const MAX_GRADE_PCT: f64 = 40.0;
/// FIT altitude is scale 5, offset 500.
const ALTITUDE_SCALE: f64 = 5.0;
const ALTITUDE_OFFSET_M: f64 = 500.0;
const DISTANCE_SCALE: f64 = 100.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CourseError {
    /// The bytes are not a FIT file the minimal decoder understands.
    Decode(DecodeError),
    /// No record carried a distance, so there is no route to follow.
    MissingDistance,
    /// No record carried an altitude, so there is no grade to drive.
    MissingAltitude,
    /// Fewer than two distinct points, or a route with no length.
    TooShort,
}

impl std::fmt::Display for CourseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CourseError::Decode(error) => write!(f, "not a decodable FIT file ({error:?})"),
            CourseError::MissingDistance => write!(f, "course records carry no distance"),
            CourseError::MissingAltitude => write!(f, "course records carry no altitude"),
            CourseError::TooShort => write!(f, "course needs at least two distinct points"),
        }
    }
}

impl std::error::Error for CourseError {}

impl From<DecodeError> for CourseError {
    fn from(error: DecodeError) -> Self {
        CourseError::Decode(error)
    }
}

/// One point of the route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoursePoint {
    pub distance_m: f64,
    pub altitude_m: f64,
}

/// One simplified run with a constant grade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CourseSegment {
    pub start_m: f64,
    pub end_m: f64,
    pub grade_pct: f64,
}

/// A decoded course: its name, the simplified points and the grade per run.
#[derive(Clone, Debug, PartialEq)]
pub struct Course {
    name: String,
    distance_m: f64,
    points: Vec<CoursePoint>,
    segments: Vec<CourseSegment>,
}

impl Course {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Total route length in metres.
    pub fn distance_m(&self) -> f64 {
        self.distance_m
    }

    pub fn points(&self) -> &[CoursePoint] {
        &self.points
    }

    pub fn segments(&self) -> &[CourseSegment] {
        &self.segments
    }

    /// The grade at a travelled distance, clamped to the trainer's range.
    pub fn grade_at(&self, distance_m: f64) -> f64 {
        let distance = distance_m.clamp(0.0, self.distance_m);
        let segment = self
            .segments
            .iter()
            .find(|segment| distance < segment.end_m)
            .or_else(|| self.segments.last());
        segment.map_or(0.0, |segment| segment.grade_pct)
    }

    /// Fraction of the route already travelled, 0.0 to 1.0.
    pub fn progress(&self, distance_m: f64) -> f64 {
        if self.distance_m <= 0.0 {
            return 0.0;
        }
        (distance_m / self.distance_m).clamp(0.0, 1.0)
    }
}

/// Decode a FIT course file. A file with no distance or no altitude is an error,
/// never a flat ride.
pub fn decode_course(bytes: &[u8]) -> Result<Course, CourseError> {
    let file = decode(bytes)?;

    let mut name = None;
    for record in &file.records {
        if record.global == GLOBAL_COURSE {
            if let Some(found) = record.string(5) {
                name = Some(found);
                break;
            }
        }
    }

    let mut raw: Vec<(f64, Option<f64>)> = Vec::new();
    for record in &file.records {
        if record.global != GLOBAL_RECORD {
            continue;
        }
        let Some(distance) = record.u32(5) else {
            continue;
        };
        let altitude = record
            .u16(2)
            .filter(|raw| *raw != u16::MAX)
            .map(|raw| f64::from(raw) / ALTITUDE_SCALE - ALTITUDE_OFFSET_M);
        raw.push((f64::from(distance) / DISTANCE_SCALE, altitude));
    }

    if raw.is_empty() {
        return Err(CourseError::MissingDistance);
    }
    if raw.iter().all(|(_, altitude)| altitude.is_none()) {
        return Err(CourseError::MissingAltitude);
    }

    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    raw.dedup_by(|a, b| a.0 == b.0);

    // Fill a missing altitude from the nearest point that has one. The PWA fills
    // forward; leading gaps need the first real altitude to be usable at all.
    let first_altitude = raw.iter().find_map(|(_, altitude)| *altitude);
    let mut previous = first_altitude.unwrap_or(0.0);
    let mut points: Vec<(f64, f64)> = Vec::with_capacity(raw.len());
    for (distance, altitude) in raw {
        match altitude {
            Some(value) => {
                previous = value;
                points.push((distance, value));
            }
            None => points.push((distance, previous)),
        }
    }

    let distance_m = points.last().map_or(0.0, |point| point.0);
    if points.len() < 2 || distance_m <= 0.0 {
        return Err(CourseError::TooShort);
    }

    let simplified = simplify(&points, SIMPLIFY_TOLERANCE_M);
    let course_points: Vec<CoursePoint> = simplified
        .iter()
        .map(|(distance, altitude)| CoursePoint {
            distance_m: *distance,
            altitude_m: *altitude,
        })
        .collect();
    let segments = segments(&simplified);

    Ok(Course {
        name: name.unwrap_or_else(|| "Course".to_owned()),
        distance_m,
        points: course_points,
        segments,
    })
}

fn segments(points: &[(f64, f64)]) -> Vec<CourseSegment> {
    let mut segments = Vec::with_capacity(points.len().saturating_sub(1));
    for pair in points.windows(2) {
        let (start_m, start_altitude) = pair[0];
        let (end_m, end_altitude) = pair[1];
        let run = end_m - start_m;
        let grade = if run <= 0.0 {
            0.0
        } else {
            100.0 * (end_altitude - start_altitude) / run
        };
        segments.push(CourseSegment {
            start_m,
            end_m,
            grade_pct: grade.clamp(MIN_GRADE_PCT, MAX_GRADE_PCT),
        });
    }
    // The last point is the end of the last run; a route ending on a single
    // point still has a grade to hold.
    if segments.is_empty() {
        segments.push(CourseSegment {
            start_m: 0.0,
            end_m: points.last().map_or(0.0, |point| point.0),
            grade_pct: 0.0,
        });
    }
    segments
}

/// Ramer-Douglas-Peucker, iterative so a long route cannot overflow the stack.
fn simplify(points: &[(f64, f64)], tolerance: f64) -> Vec<(f64, f64)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    let squared = tolerance * tolerance;

    while let Some((first, last)) = stack.pop() {
        let mut best = squared;
        let mut index = None;
        for i in first + 1..last {
            let distance = segment_distance_squared(points[i], points[first], points[last]);
            if distance > best {
                best = distance;
                index = Some(i);
            }
        }
        if let Some(index) = index {
            keep[index] = true;
            stack.push((first, index));
            stack.push((index, last));
        }
    }

    points
        .iter()
        .zip(keep)
        .filter_map(|(point, kept)| kept.then_some(*point))
        .collect()
}

fn segment_distance_squared(point: (f64, f64), start: (f64, f64), end: (f64, f64)) -> f64 {
    let (px, py) = point;
    let (ax, ay) = start;
    let (bx, by) = end;
    let dx = bx - ax;
    let dy = by - ay;
    let length_squared = dx * dx + dy * dy;
    if length_squared == 0.0 {
        return (px - ax) * (px - ax) + (py - ay) * (py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / length_squared).clamp(0.0, 1.0);
    let x = ax + t * dx;
    let y = ay + t * dy;
    (px - x) * (px - x) + (py - y) * (py - y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages;
    use crate::value::{BaseType, DataMessage, Field, Scalar, Timestamp};
    use crate::FitWriter;

    /// A minimal course: file_id, one course message, and one record per point.
    fn fixture(name: &str, points: &[(f64, Option<f64>)]) -> Vec<u8> {
        let mut writer = FitWriter::new();
        writer.push(&messages::file_id(Timestamp::from_wire(0)));
        writer.push(&DataMessage {
            global: GLOBAL_COURSE,
            local: 5,
            fields: vec![Field::bytes(
                5,
                BaseType::String,
                [name.as_bytes(), &[0]].concat(),
            )],
        });
        for (distance, altitude) in points {
            let mut fields = vec![Field::scalar(
                5,
                BaseType::U32,
                Some(Scalar::U32((distance * DISTANCE_SCALE) as u32)),
            )];
            if let Some(altitude) = altitude {
                fields.push(Field::scalar(
                    2,
                    BaseType::U16,
                    Some(Scalar::U16(
                        ((altitude + ALTITUDE_OFFSET_M) * ALTITUDE_SCALE) as u16,
                    )),
                ));
            }
            writer.push(&DataMessage {
                global: GLOBAL_RECORD,
                local: 3,
                fields,
            });
        }
        writer.finish()
    }

    #[test]
    fn a_course_decodes_its_name_points_and_grade_sequence() {
        let course = decode_course(&fixture(
            "Climb",
            &[
                (0.0, Some(100.0)),
                (100.0, Some(110.0)),
                (200.0, Some(110.0)),
                (300.0, Some(95.0)),
            ],
        ))
        .expect("the course decodes");

        assert_eq!(course.name(), "Climb");
        assert_eq!(course.distance_m(), 300.0);
        assert_eq!(course.points().len(), 4);
        assert_eq!(course.grade_at(0.0), 10.0);
        assert_eq!(course.grade_at(50.0), 10.0);
        assert_eq!(course.grade_at(150.0), 0.0);
        assert_eq!(course.grade_at(250.0), -15.0);
        assert_eq!(course.progress(150.0), 0.5);
    }

    #[test]
    fn a_noisy_climb_is_simplified_instead_of_spiking_the_grade() {
        let noisy = [
            (0.0, Some(100.0)),
            (25.0, Some(100.2)),
            (50.0, Some(99.9)),
            (75.0, Some(100.1)),
            (100.0, Some(110.0)),
        ];
        let course = decode_course(&fixture("Noisy", &noisy)).expect("the course decodes");

        assert!(
            course.points().len() < noisy.len(),
            "points below the tolerance are dropped"
        );
        assert!(
            course
                .segments()
                .iter()
                .all(|segment| segment.grade_pct.abs() <= 40.0),
            "grades stay in the trainer's range"
        );
    }

    /// Course files from a real device compress the timestamp header, which
    /// omits the timestamp field from the record. The course still decodes.
    #[test]
    fn a_compressed_timestamp_course_decodes() {
        use crate::crc;
        use crate::header::FileHeader;

        let mut data = vec![0x40, 0, 0, 20, 0, 3];
        data.extend([253, 4, 0x86]); // timestamp, U32
        data.extend([5, 4, 0x86]); // distance, U32
        data.extend([2, 2, 0x84]); // altitude, U16
        for (distance, altitude, offset) in [(0.0, 100.0, 0u8), (100.0, 110.0, 1), (200.0, 95.0, 2)]
        {
            data.push(0x80 | offset); // compressed header, local type 0
            data.extend(((distance * DISTANCE_SCALE) as u32).to_le_bytes());
            data.extend((((altitude + ALTITUDE_OFFSET_M) * ALTITUDE_SCALE) as u16).to_le_bytes());
        }
        let header = FileHeader {
            data_size: data.len() as u32,
            ..FileHeader::default()
        }
        .encode();
        let mut file = header.to_vec();
        file.extend(data);
        let checksum = crc::checksum(&file);
        file.extend(checksum.to_le_bytes());

        let course = decode_course(&file).expect("the compressed course decodes");
        assert_eq!(course.distance_m(), 200.0);
        assert_eq!(course.grade_at(10.0), 10.0);
        assert_eq!(course.grade_at(150.0), -15.0);
    }

    #[test]
    fn a_course_without_altitude_is_rejected() {
        assert_eq!(
            decode_course(&fixture("Flat", &[(0.0, None), (100.0, None)])),
            Err(CourseError::MissingAltitude)
        );
    }

    #[test]
    fn a_course_without_distance_is_rejected() {
        let mut writer = FitWriter::new();
        writer.push(&messages::file_id(Timestamp::from_wire(0)));
        writer.push(&DataMessage {
            global: GLOBAL_RECORD,
            local: 3,
            fields: vec![Field::scalar(2, BaseType::U16, Some(Scalar::U16(3_000)))],
        });
        assert_eq!(
            decode_course(&writer.finish()),
            Err(CourseError::MissingDistance)
        );
    }

    #[test]
    fn a_single_point_course_is_rejected() {
        assert_eq!(
            decode_course(&fixture("Point", &[(0.0, Some(100.0))])),
            Err(CourseError::TooShort)
        );
    }
}
