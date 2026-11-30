# ADR-0001: Separate the trainer channel from role links

- Status: Accepted
- Date: 2026-11-29

## Context

The integration notes describe "BLE device" with "dropout + auto-reconnect" as one idea. The code has two different connection shapes:

- One controllable trainer link that writes resistance targets and retries a dropped link with a bounded backoff of 1, 2, 4, 8, 15 seconds before giving up (`service/src/radio.rs`).
- N independent read-only sensor links, one per role, that have no reconnect by design: when a notification stream ends, the worker reports a disconnect and the rider decides (`service/src/radio/sensor.rs`).

Using one name for both caused a false bug report ("HR links do not auto-reconnect") and risks future specs demanding the wrong behavior for one shape or the other.

## Decision

Use two distinct domain terms, recorded in `GLOSSARY.md`:

- **Trainer channel** — the single controllable connection; reconnect with bounded backoff is a trainer-channel concept.
- **Role link** — a read-only connection for one advertised role; a dropped role link is reported, never silently retried.

"Reconnect" without qualification always means the trainer channel.

## Consequences

- Specs and tickets must name which channel they change.
- No code change is required by this ADR; it is a vocabulary decision.
- The historical "BLE device" state machine in `MIGRATION_ANALYSIS.md` must be read as the trainer channel only.
