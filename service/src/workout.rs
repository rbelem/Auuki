//! The workout library on disk and the wire plan it publishes.
//!
//! Files are the source of truth: every `.zwo` in the directory becomes one row.
//! A malformed file stays a row with an error, so one bad document never hides the
//! valid ones. The plan conversion is pure, so a view and a test see the same
//! intervals the service will ride.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use auuki_domain::{parse_zwo, Interval, Step, StepKind, Target as DomainTarget, Workout};

use crate::rpc::{
    PlanInterval, PlanMessage, PlanTarget, WorkoutDraft, WorkoutLibrary, WorkoutMeta, WorkoutPlan,
    WorkoutStepKind, WorkoutSummary,
};

/// The plan an interval timeline rides. Built when the workout starts, so the
/// target watts reflect the current FTP.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub workout_id: String,
    pub plan: WorkoutPlan,
    /// 3..1 before the first interval; None while riding or when finished.
    pub countdown: Option<u8>,
    pub elapsed_s: f64,
    pub text: Option<String>,
    pub finished: bool,
}

/// What the core must do after one tick of the interval clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// The clock advanced inside the current interval.
    Continue,
    /// The clock crossed into `index`; apply its target and reset the clock.
    Begin(usize),
    /// The last interval elapsed.
    Finish,
}

impl Timeline {
    /// Advance one started second. The session's interval index is the cursor, so
    /// the timeline never keeps a second copy of it.
    pub fn tick(&mut self, index: usize) -> Tick {
        if let Some(countdown) = self.countdown {
            let next = countdown.saturating_sub(1);
            if next == 0 {
                self.countdown = None;
                self.text = None;
                self.elapsed_s = 0.0;
                return Tick::Begin(0);
            }
            self.countdown = Some(next);
            self.text = Some(format!("Starting in {next}"));
            return Tick::Continue;
        }
        if self.finished {
            return Tick::Continue;
        }
        let Some(interval) = self.plan.intervals.get(index) else {
            self.finished = true;
            return Tick::Finish;
        };
        if interval.duration_s <= 0.0 {
            return self.next_or_finish(index);
        }
        self.elapsed_s += 1.0;
        if self.elapsed_s >= interval.duration_s {
            return self.next_or_finish(index);
        }
        self.text = active_text(&self.plan, index, self.elapsed_s);
        Tick::Continue
    }

    fn next_or_finish(&mut self, index: usize) -> Tick {
        let next = index + 1;
        if next >= self.plan.intervals.len() {
            self.finished = true;
            self.text = None;
            return Tick::Finish;
        }
        self.elapsed_s = 0.0;
        Tick::Begin(next)
    }
}

/// The workout files and the rider's selection.
pub struct Library {
    dir: Option<PathBuf>,
    entries: Vec<Entry>,
    /// Plans loaded from a planned workout rather than a file. They are selectable and
    /// startable exactly like a library row, without writing a file the rider did not ask for.
    adopted: BTreeMap<String, AdoptedWorkout>,
    selected: Option<String>,
}

struct Entry {
    id: String,
    workout: Option<Workout>,
    error: Option<String>,
}

struct AdoptedWorkout {
    name: String,
    category: String,
    plan: WorkoutPlan,
}

impl Library {
    /// Scan the directory, creating it when it is missing. A missing directory is
    /// an empty library, never an error: the rider can import the first file.
    pub fn load(dir: Option<PathBuf>) -> Self {
        if let Some(dir) = &dir {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut library = Self {
            dir,
            entries: Vec::new(),
            adopted: BTreeMap::new(),
            selected: None,
        };
        library.refresh();
        library
    }

    /// Read every `.zwo` file again, keeping the selection when its file is still
    /// present. Called on load and after an import or a save.
    pub fn refresh(&mut self) {
        self.entries = self.scan();
        let selected_exists = self.selected.as_ref().is_some_and(|id| {
            self.entries.iter().any(|entry| &entry.id == id)
                || self.adopted.contains_key(id.as_str())
        });
        if !selected_exists {
            self.selected = self
                .entries
                .iter()
                .find(|entry| entry.workout.is_some())
                .map(|entry| entry.id.clone())
                .or_else(|| self.adopted.keys().next().cloned());
        }
    }

    fn scan(&self) -> Vec<Entry> {
        let Some(dir) = &self.dir else {
            return Vec::new();
        };
        let Ok(read) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = read
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zwo"))
            })
            .collect();
        files.sort();
        files
            .into_iter()
            .map(|path| {
                let id = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                match std::fs::read_to_string(&path) {
                    Ok(text) => match parse_zwo(&text) {
                        Ok(workout) => Entry {
                            id,
                            workout: Some(workout),
                            error: None,
                        },
                        Err(error) => Entry {
                            id,
                            workout: None,
                            error: Some(error.to_string()),
                        },
                    },
                    Err(error) => Entry {
                        id,
                        workout: None,
                        error: Some(error.to_string()),
                    },
                }
            })
            .collect()
    }

    /// The wire list. A malformed entry keeps its id and error so the rider can see
    /// which file failed.
    pub fn wire(&self) -> WorkoutLibrary {
        let mut workouts: Vec<WorkoutSummary> = self
            .entries
            .iter()
            .map(|entry| {
                let selected = self.selected.as_deref() == Some(entry.id.as_str());
                match &entry.workout {
                    Some(workout) => WorkoutSummary {
                        id: entry.id.clone(),
                        name: display_name(&entry.id, workout),
                        category: workout.meta.category.clone(),
                        duration_s: workout.meta.duration_secs,
                        selected,
                        error: None,
                        meta: WorkoutMeta {
                            author: workout.meta.author.clone(),
                            name: workout.meta.name.clone(),
                            description: workout.meta.description.clone(),
                            category: workout.meta.category.clone(),
                            subcategory: workout.meta.subcategory.clone(),
                            sport_type: workout.meta.sport_type.clone(),
                            tags: workout.meta.tags.clone(),
                        },
                        plan: plan_of(workout, 0),
                    },
                    None => WorkoutSummary {
                        id: entry.id.clone(),
                        name: entry.id.clone(),
                        category: String::new(),
                        duration_s: 0.0,
                        selected,
                        error: entry.error.clone(),
                        meta: WorkoutMeta {
                            name: entry.id.clone(),
                            ..WorkoutMeta::default()
                        },
                        plan: WorkoutPlan::default(),
                    },
                }
            })
            .collect();
        for (id, adopted) in &self.adopted {
            if workouts.iter().any(|workout| &workout.id == id) {
                continue;
            }
            workouts.push(WorkoutSummary {
                id: id.clone(),
                name: adopted.name.clone(),
                category: adopted.category.clone(),
                duration_s: plan_duration(&adopted.plan),
                selected: self.selected.as_deref() == Some(id.as_str()),
                error: None,
                meta: WorkoutMeta {
                    name: adopted.name.clone(),
                    category: adopted.category.clone(),
                    ..WorkoutMeta::default()
                },
                plan: adopted.plan.clone(),
            });
        }
        WorkoutLibrary {
            workouts,
            selected: self.selected.clone(),
        }
    }

    pub fn selected(&self) -> Option<&Workout> {
        let id = self.selected.as_deref()?;
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.workout.as_ref())
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Select a row by id. Returns false for an id the library does not know.
    pub fn select(&mut self, id: &str) -> bool {
        if self.entries.iter().any(|entry| entry.id == id) || self.adopted.contains_key(id) {
            self.selected = Some(id.to_owned());
            true
        } else {
            false
        }
    }

    /// Parse a ZWO document, then write it to the directory. Nothing is written
    /// before the document parses, so a rejected import leaves the library as it was.
    pub fn import(&mut self, name: &str, contents: &str) -> Result<String, String> {
        let Some(dir) = self.dir.clone() else {
            return Err("no workout directory configured".to_owned());
        };
        parse_zwo(contents).map_err(|error| error.to_string())?;
        let id = file_id(name);
        write_atomically(&dir.join(format!("{id}.zwo")), contents)?;
        self.refresh();
        self.selected = Some(id.clone());
        Ok(id)
    }

    /// Write a draft as a ZWO document. The writer's output is parsed again before
    /// the file lands, so an editor bug cannot persist a document the service
    /// itself cannot read.
    pub fn save(&mut self, draft: &WorkoutDraft, ftp: u16) -> Result<String, String> {
        let Some(dir) = self.dir.clone() else {
            return Err("no workout directory configured".to_owned());
        };
        let workout = workout_from_draft(draft, ftp)?;
        let document = auuki_domain::write_zwo(&workout).map_err(|error| error.to_string())?;
        parse_zwo(&document).map_err(|error| error.to_string())?;
        let id = draft
            .id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| file_id(&draft.name));
        write_atomically(&dir.join(format!("{id}.zwo")), &document)?;
        self.refresh();
        self.selected = Some(id.clone());
        Ok(id)
    }

    /// Adopt a planned workout's plan as a selectable, startable row. The plan is already
    /// the wire shape, so it needs no ZWO round trip.
    pub fn adopt(&mut self, id: &str, name: &str, category: &str, plan: WorkoutPlan) {
        self.adopted.insert(
            id.to_owned(),
            AdoptedWorkout {
                name: name.to_owned(),
                category: category.to_owned(),
                plan,
            },
        );
        self.selected = Some(id.to_owned());
    }

    /// The selected workout's plan, with absolute watts resolved from the current FTP.
    /// A planned plan and a file plan take the same path from here.
    pub fn selected_plan(&self, ftp: u16) -> Option<(String, WorkoutPlan)> {
        let id = self.selected.clone()?;
        if let Some(adopted) = self.adopted.get(&id) {
            return Some((id, resolve_plan(&adopted.plan, ftp)));
        }
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.workout.as_ref())
            .map(|workout| (id, plan_of(workout, ftp)))
    }
}

fn write_atomically(path: &Path, contents: &str) -> Result<(), String> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, contents)
        .and_then(|_| std::fs::rename(&temp, path))
        .map_err(|error| error.to_string())
}

/// The library name, falling back to the file stem when the document did not name
/// itself (the parser's "Custom" default).
fn display_name(id: &str, workout: &Workout) -> String {
    let name = workout.meta.name.trim();
    if name.is_empty() || name == "Custom" {
        id.to_owned()
    } else {
        name.to_owned()
    }
}

/// A file stem that cannot escape the workout directory.
pub fn file_id(name: &str) -> String {
    let stem = Path::new(name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "workout".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// The wire plan. `ftp` of zero leaves absolute watts absent, so a percent target
/// stays a percent until the settings document supplies an FTP.
pub fn plan_of(workout: &Workout, ftp: u16) -> WorkoutPlan {
    WorkoutPlan {
        intervals: workout
            .intervals
            .iter()
            .map(|interval| plan_interval(interval, ftp))
            .collect(),
    }
}

fn plan_interval(interval: &Interval, ftp: u16) -> PlanInterval {
    PlanInterval {
        duration_s: interval.duration.time().unwrap_or(0.0),
        distance_m: interval.duration.distance(),
        kind: interval
            .steps
            .first()
            .map(|step| step_kind(step, &interval.steps))
            .unwrap_or_default(),
        target: interval
            .steps
            .first()
            .map(|step| plan_target(&step.body().target, ftp))
            .unwrap_or_default(),
        end_target: interval
            .steps
            .last()
            .filter(|_| interval.steps.len() > 1)
            .map(|step| plan_target(&step.body().target, ftp)),
        messages: interval_messages(interval),
    }
}

fn step_kind(step: &Step, steps: &[Step]) -> WorkoutStepKind {
    if matches!(step.body().target, DomainTarget::FreeRide)
        && steps
            .iter()
            .all(|step| matches!(step.body().target, DomainTarget::FreeRide))
    {
        return WorkoutStepKind::FreeRide;
    }
    match step.kind() {
        StepKind::Warmup => WorkoutStepKind::Warmup,
        StepKind::Cooldown => WorkoutStepKind::Cooldown,
        StepKind::Interval => WorkoutStepKind::Interval,
        StepKind::Recovery => WorkoutStepKind::Recovery,
        StepKind::Ramp => WorkoutStepKind::Ramp,
        StepKind::Steady => WorkoutStepKind::Steady,
    }
}

fn plan_target(target: &DomainTarget, ftp: u16) -> PlanTarget {
    let mut plan = PlanTarget::default();
    match target {
        DomainTarget::Power { power, cadence } => {
            plan.ftp_percent = Some(power.percent());
            plan.cadence_rpm = cadence.map(|cadence| cadence.rpm());
        }
        DomainTarget::Slope { slope, cadence } => {
            plan.slope_percent = Some(slope.percent() as f32);
            plan.cadence_rpm = cadence.map(|cadence| cadence.rpm());
        }
        DomainTarget::PowerAndSlope {
            power,
            slope,
            cadence,
        } => {
            plan.ftp_percent = Some(power.percent());
            plan.slope_percent = Some(slope.percent() as f32);
            plan.cadence_rpm = cadence.map(|cadence| cadence.rpm());
        }
        DomainTarget::Cadence(cadence) => {
            plan.cadence_rpm = Some(cadence.rpm());
        }
        // A heart-rate target has no trainer write; keep it out of the plan until
        // the wire carries one.
        DomainTarget::Hr(_) => {}
        DomainTarget::FreeRide => {}
    }
    fill_watts(&mut plan, ftp);
    plan
}

/// Fill an interval's absolute watts from its percent target. A zero FTP leaves watts
/// absent, so the plan stays a percent until the settings document supplies one.
fn fill_watts(target: &mut PlanTarget, ftp: u16) {
    if ftp == 0 {
        return;
    }
    target.watts = target
        .ftp_percent
        .map(|percent| (percent / 100.0 * f64::from(ftp)).round())
        .and_then(|watts| u16::try_from(watts as i64).ok());
}

fn resolve_plan(plan: &WorkoutPlan, ftp: u16) -> WorkoutPlan {
    let mut plan = plan.clone();
    for interval in &mut plan.intervals {
        fill_watts(&mut interval.target, ftp);
        if let Some(end) = interval.end_target.as_mut() {
            fill_watts(end, ftp);
        }
    }
    plan
}

fn plan_duration(plan: &WorkoutPlan) -> f64 {
    plan.intervals
        .iter()
        .map(|interval| interval.duration_s.max(0.0))
        .sum()
}

fn interval_messages(interval: &Interval) -> Vec<PlanMessage> {
    let mut messages = Vec::new();
    let mut step_start = 0.0;
    for step in &interval.steps {
        let seconds = step.body().duration.time().unwrap_or(0.0);
        for message in &step.body().messages {
            messages.push(PlanMessage {
                offset_s: step_start + message.offset,
                duration_s: message.duration,
                message: message.message.clone(),
            });
        }
        step_start += seconds;
    }
    messages
}

/// The coach message whose window contains the workout-global time. The message's
/// duration is clamped to its interval, so a late message cannot outlive its step.
pub fn active_text(
    plan: &WorkoutPlan,
    interval_index: usize,
    interval_elapsed_s: f64,
) -> Option<String> {
    let interval = plan.intervals.get(interval_index)?;
    interval
        .messages
        .iter()
        .rfind(|message| {
            let start = message.offset_s;
            let end = message
                .duration_s
                .map(|duration| start + f64::from(duration))
                .unwrap_or(interval.duration_s)
                .min(interval.duration_s);
            interval_elapsed_s >= start && interval_elapsed_s < end
        })
        .map(|message| message.message.clone())
}

/// The absolute target for a plan interval. A slope outranks power, matching the
/// session's source precedence; a cadence-only or free-ride interval writes nothing.
pub fn control_target(target: &PlanTarget) -> Option<crate::rpc::Target> {
    if let Some(grade) = target.slope_percent {
        return Some(crate::rpc::Target::Sim { grade_pct: grade });
    }
    target.watts.map(|watts| crate::rpc::Target::Erg { watts })
}

mod draft;
pub use draft::workout_from_draft;
