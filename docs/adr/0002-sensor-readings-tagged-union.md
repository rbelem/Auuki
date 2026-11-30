# ADR-0002: Represent sensor readings as a tagged union, not fields on PowerSample

- Status: Accepted
- Date: 2026-11-29

## Context

`PowerSample` is a `Copy` struct carrying watts plus optional cadence, speed and heart rate. It is named and shaped for the trainer/power path. Three new inputs do not fit it:

- SmO2 percentage and core temperature are not power measurements.
- RR intervals are a series of values per second, not a scalar.

Extending `PowerSample` with optional fields would make its name a lie and let illegal combinations exist. Bypassing it into the wire snapshot would duplicate decoding and lose the single seam the session already consumes.

## Decision

Introduce a `SensorReading` enum: one tagged variant per role with a codec (`HeartRate`, `SpeedCadence`, `Power`, `SmO2`, `CoreTemp`, ...). Role links emit `SensorReading`; the trainer channel keeps emitting `PowerSample`. Metrics resolution projects whichever readings are live into `protocol::Metrics`.

## Consequences

- Adding a role is one new variant plus one decoder — no change to the trainer path.
- A role with no codec cannot produce a reading; this makes "recognized role" and "usable role" distinguishable in the type system.
- The `Copy` constraint on `PowerSample` stays; `SensorReading` may own its RR-interval vector.
- FIT recording gains an explicit RR-interval path from the heart-rate variant to `fit::Sample.hrv`.

## Amendment (ticket #14)

A controller role has a codec but no metric. OpenBikeControl and the Race Controller emit `LinkEvent::Control` (button reports) instead of `SensorReading`; the service turns those reports into session commands against the current target and watch status. Measurement roles keep the tagged-union path unchanged.
