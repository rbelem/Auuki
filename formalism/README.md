# Formal models and verification

Quint specifications for the critical state machines of the Auuki native migration.

## Why formal models

The migration replaces a JavaScript PWA whose state is a mutable `db` object
behind a 200+ event string bus `xf` (built on `window.dispatchEvent`). Those
implicit state machines are where historically fixed bugs lived. In Rust they
become enums + pure transition functions; in Quint they become checkable models.

## Models

- `session.qnt` — watch/recording session, workout status, auto-start and
  auto-pause counters, control-mode precedence. Encodes the bugs from commits
  `443c7f7`, `1c89d44`, `ac0ec21` as invariants.
- `sync.qnt` — per-service cloud sync: auth and upload states, rate-limit queue
  retention, and the FIT generation a send reads. Encodes the upload-race fix
  (`dbe6bc8`) as `sentNeverAhead`. Properties use `val` because the pre-commit
  hook pins Quint 0.33; `verify.sh` checks them as invariants on 0.35.
- `service_split.qnt` — UI ↔ persistent service. UI actions (attach, detach,
  crash, resync, deliver) must not mutate authoritative service state; service
  state is monotonic; liveness is structural (a heartbeat is always enabled
  when the service is alive, regardless of UI attachment).

## Run

```sh
# Inside the devbox environment (recommended):
devbox run verify:formal

# Or directly:
bash formalism/verify.sh
# Uses: npx --yes @informalsystems/quint@0.35.0
```

## Verification results (2026-11-29)

| Model | Relation | Property | Result |
|---|---|---|---|
| session | step (20 steps, 500 samples) | 7 invariants | PASS — no violation |
| service_split | step (20 steps, 1000 samples) | committedMonotonic, absentUIOwnsNothing, queueBounded | PASS |
| service_split | uiStep (20 steps, 500 samples) | uiStepDoesNotMutateService | PASS |
| sync | step (20 steps, 1000 samples) | 5 auth/upload/queue invariants | PASS |

### Counterexample found and fixed during modeling

The first draft of `service_split.qnt` asserted
`ui == Absent implies alive`. Quint produced a counterexample:
`state 0 {ui: Absent, alive: true} → state 1 {ui: Absent, alive: false}` via
the `serviceCrash` action. The model was wrong, not the architecture: an
independent service crash is a legitimate failure mode that the platform
restart handles. The property was replaced with `uiStepDoesNotMutateService`,
checked under the UI-only step relation, which is the actual guarantee.
