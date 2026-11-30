# ADR-0004: The service owns one link state machine

- Status: Accepted
- Date: 2026-11-30

## Context

`auuki-ble` carried a pure BLE connection machine (`device::transition`) that no
production code called. The service modelled the same states with its own
assignments in `service::links`, and the two could disagree. Ticket #37 asked for
one owner.

Two shapes share the states but not the retry rule from ADR-0001. The trainer
channel retries a dropout with bounded backoff; a role link reports the dropout
and stays down.

## Decision

The service owns the machine in `service/src/link.rs`. It is a pure
`transition(status, event, reconnect) -> status` reducer. The trainer thread and
the role-link workers remain the effect executors: they connect, retry, reset and
close. Every Connecting, Connected, Disconnecting and Disconnected the wire sees
comes from this reducer.

`auuki-ble::device` is deleted. Its `LinkError` moves to `auuki_ble::source` and
its invariants (no reconnect after an intentional disconnect, a dropout only from
a live link, a failed connect never retrying) move to the new reducer and its
tests. Radio-specific ordering (reset, stop services, drop GATT) stays in the
trainer thread because a state machine cannot see a trainer.

A connect request for a role with no measurement codec is rejected at the
protocol boundary with `ServiceEventBody::DeviceRejected`, before a slot is
published. `DeviceRole::has_measurement_codec` is the single definition of
"usable role".

## Consequences

- One source of truth for link status; the unused machine cannot drift.
- A dropout now shows Connecting during the bounded retry instead of leaving the
  status Connected until the retry either succeeds or gives up.
- A rejected role is a typed event, so the chooser can explain it.
- Adding a role with no codec needs no service change: the BLE crate's role
  predicate rejects it automatically.
