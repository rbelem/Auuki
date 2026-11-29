use auuki_domain::{parse_zwo, CadenceTarget, Duration, StepKind, Target};

mod common;
use common::{cadence, close, power, slope};

fn document(body: &str) -> String {
    format!(
        "<workout_file><author>Flux</author><name>Test Workout</name><category>Sweet Spot</category><sporttype>bike</sporttype><workout>{body}</workout></workout_file>"
    )
}

const STEADY_BODY: &str = r#"
<SteadyState Duration="10" Power="0.50"/>
<SteadyState Duration="15" Power="0.90"/>
<SteadyState Duration="10" Power="0.70" Slope="2.1" Cadence="90"/>
<SteadyState Duration="15" Power="0.92" Cadence="80"/>
<IntervalsT Repeat="2" OnDuration="40" OffDuration="20" OnPower="1.21" OffPower="0.7" OnSlope="4.8" OffSlope="0"/>
<SteadyState Duration="10" Cadence="90"/>"#;

const TEXT_BODY: &str = r#"
<SteadyState Duration="10" Power="0.50"><textevent timeoffset="0" message="01 SteadyState 01 message +00 10s" duration="10"/></SteadyState>
<SteadyState Duration="20" Power="0.90"><textevent timeoffset="0" message="02 SteadyState 01 message +00 10s" duration="10"/><textevent timeoffset="10" message="02 SteadyState 02 message +10 10s" duration="10"/></SteadyState>
<SteadyState Duration="60" Power="0.50"><textevent timeoffset="10" message="03 SteadyState 01 message +10 10s" duration="10"/><textevent timeoffset="30" message="03 SteadyState 02 message +30 10s" duration="10"/><textevent timeoffset="50" message="03 SteadyState 03 message +50 10s" duration="10"/></SteadyState>
<FreeRide Duration="10"><textevent timeoffset="0" message="04 FreeRide 01 message +00 10s" duration="10"/></FreeRide>
<IntervalsT Repeat="2" OnDuration="10" OffDuration="5" OnPower="1.21" OffPower="0.7"><textevent timeoffset="0" message="05 IntervalsT 01 message +00 10s" duration="10"/><textevent timeoffset="10" message="05 IntervalsT 02 message +00 05s" duration="5"/><textevent timeoffset="15" message="05 IntervalsT 03 message +00 10s" duration="10"/><textevent timeoffset="25" message="05 IntervalsT 04 message +00 05s" duration="5"/></IntervalsT>"#;

const RAMP_BODY: &str = r#"
<Warmup Duration="30" PowerLow="0.30" PowerHigh="0.60"><textevent timeoffset="15" message="ramp +15s" duration="5"/></Warmup>
<FreeRide Duration="60" Sim="1,20,2,40"/>
<Cooldown Duration="30" PowerLow="0.60" PowerHigh="0.30"/>"#;

#[test]
fn steady_and_intervals_keep_their_targets() {
    let workout = parse_zwo(&document(STEADY_BODY)).expect("fixture parses");
    assert_eq!(workout.meta.author, "Flux");
    assert_eq!(workout.meta.sport_type, "bike");
    close(workout.meta.duration_secs, 180.0);
    assert_eq!(workout.intervals.len(), 9);

    let steady = [
        (StepKind::Steady, 10.0, 0.5, None, None),
        (StepKind::Steady, 15.0, 0.9, None, None),
        (StepKind::Steady, 10.0, 0.7, Some(2.1), Some(90)),
        (StepKind::Steady, 15.0, 0.92, None, Some(80)),
    ];
    for (index, (kind, seconds, watts, grade, rpm)) in steady.iter().enumerate() {
        let interval = &workout.intervals[index];
        assert_eq!(interval.duration, Duration::Time(*seconds));
        assert_eq!(interval.steps[0].kind(), *kind);
        close(power(&interval.steps[0]), *watts);
        assert_eq!(slope(&interval.steps[0]), *grade);
        assert_eq!(cadence(&interval.steps[0]), *rpm);
    }

    let repeats = [
        (4, StepKind::Interval, 40.0, 1.21, Some(4.8)),
        (5, StepKind::Recovery, 20.0, 0.7, Some(0.0)),
        (6, StepKind::Interval, 40.0, 1.21, Some(4.8)),
        (7, StepKind::Recovery, 20.0, 0.7, Some(0.0)),
    ];
    for (index, kind, seconds, watts, grade) in repeats {
        let interval = &workout.intervals[index];
        assert_eq!(interval.duration, Duration::Time(seconds));
        assert_eq!(interval.steps[0].kind(), kind);
        close(power(&interval.steps[0]), watts);
        assert_eq!(slope(&interval.steps[0]), grade);
    }

    // The browser parser fills 0 W and 0 percent here; the typed model keeps
    // cadence-only as its own target so the controller cannot miss the intent.
    assert_eq!(
        workout.intervals[8].steps[0].body().target,
        Target::Cadence(CadenceTarget::new(90))
    );
}

#[test]
fn text_events_land_on_the_step_that_owns_their_offset() {
    let workout = parse_zwo(&document(TEXT_BODY)).expect("fixture parses");
    assert_eq!(workout.intervals.len(), 8);
    close(workout.meta.duration_secs, 130.0);

    let second = &workout.intervals[1];
    let messages = &second.steps[0].body().messages;
    assert_eq!(messages.len(), 2);
    close(messages[1].offset, 10.0);
    assert_eq!(messages[1].duration, Some(10));
    assert_eq!(messages[1].message, "02 SteadyState 02 message +10 10s");

    let long = &workout.intervals[2];
    let offsets: Vec<f64> = long.steps[0]
        .body()
        .messages
        .iter()
        .map(|e| e.offset)
        .collect();
    assert_eq!(offsets, vec![10.0, 30.0, 50.0]);

    let free_ride = &workout.intervals[3];
    assert_eq!(free_ride.steps[0].body().target, Target::FreeRide);
    assert_eq!(free_ride.steps[0].body().messages.len(), 1);

    let expected = [
        (StepKind::Interval, 10.0, "05 IntervalsT 01 message +00 10s"),
        (StepKind::Recovery, 5.0, "05 IntervalsT 02 message +00 05s"),
        (StepKind::Interval, 10.0, "05 IntervalsT 03 message +00 10s"),
        (StepKind::Recovery, 5.0, "05 IntervalsT 04 message +00 05s"),
    ];
    for (index, (kind, seconds, message)) in expected.iter().enumerate() {
        let interval = &workout.intervals[4 + index];
        assert_eq!(interval.steps[0].kind(), *kind);
        assert_eq!(interval.duration, Duration::Time(*seconds));
        assert_eq!(interval.steps[0].body().messages.len(), 1);
        assert_eq!(interval.steps[0].body().messages[0].message, *message);
        close(interval.steps[0].body().messages[0].offset, 0.0);
    }
}

#[test]
fn ramps_and_sim_slices_keep_their_shape() {
    let workout = parse_zwo(&document(RAMP_BODY)).expect("fixture parses");
    assert_eq!(workout.intervals.len(), 3);
    close(workout.meta.duration_secs, 120.0);

    let warmup = &workout.intervals[0];
    assert_eq!(warmup.duration, Duration::Time(30.0));
    assert_eq!(warmup.steps.len(), 3);
    for step in &warmup.steps {
        assert_eq!(step.kind(), StepKind::Warmup);
        assert_eq!(step.body().duration, Duration::Time(10.0));
    }
    close(power(&warmup.steps[0]), 0.30);
    close(power(&warmup.steps[1]), 0.45);
    close(power(&warmup.steps[2]), 0.60);
    assert_eq!(warmup.steps[0].body().messages.len(), 0);
    assert_eq!(warmup.steps[1].body().messages.len(), 1);
    close(warmup.steps[1].body().messages[0].offset, 5.0);

    let sim = &workout.intervals[1];
    assert_eq!(sim.duration, Duration::Time(60.0));
    assert_eq!(sim.steps.len(), 2);
    close(slope(&sim.steps[0]).unwrap(), 1.0);
    close(slope(&sim.steps[1]).unwrap(), 2.0);
    close(power(&sim.steps[0]), 0.0);

    let cooldown = &workout.intervals[2];
    assert_eq!(cooldown.steps.len(), 3);
    for step in &cooldown.steps {
        assert_eq!(step.kind(), StepKind::Cooldown);
    }
    close(power(&cooldown.steps[0]), 0.60);
    close(power(&cooldown.steps[1]), 0.45);
    close(power(&cooldown.steps[2]), 0.30);
}
