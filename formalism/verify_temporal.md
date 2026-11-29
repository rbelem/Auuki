# Temporal verification with `quint verify`

`formalism/verify.sh` runs `quint run`, which samples random traces. It can find a
violation but it cannot prove one absent. `quint verify` drives Apalache, which
checks every trace up to `--max-steps` symbolically. This note records the exact
command, what it actually did on 2026-11-29, and what it still cannot claim.

## Exact command

```sh
npx --yes @informalsystems/quint@0.35.0 verify formalism/session.qnt \
  --main=session --step=step --max-steps=10
```

`--init` defaults to `init` and `--step` defaults to `step`, so naming them is
optional. `--invariants` is also optional. Without it, quint checks every
`invariant` in the module. The run below reported 8 state invariants at each
step. Add `--invariants=testWorkoutNeverAutoPauses noDuplicateWorkoutStart` to
narrow it.

## Attempt result (2026-11-29, this machine)

| Field | Value |
|---|---|
| Spec | `formalism/session.qnt`, `main=session` |
| Bound | `--max-steps=10` |
| Outcome | `[ok] No violation found (179972ms)` |
| Exit status | 0 |
| Apalache | 0.62.4, auto-downloaded to `~/.quint/apalache-dist-0.62.4` |
| JVM | OpenJDK 21.0.13 |

Tail of the run:

```
State 10: Checking 8 state invariants
State 10: state invariant 7 holds.
Step 10: picking a transition out of 1 transition(s)
The outcome is: NoError
[ok] No violation found (179972ms).
You may increase --max-steps.
```

This is a bounded result. It says no invariant fails on any trace of up to ten
steps. It is not an unbounded proof, and it does not cover `service_split.qnt`.

## Prerequisites and limitations

1. **Apalache is not in `devbox.lock`.** The first `quint verify` downloads the
   Apalache distribution from the network into `~/.quint/` and starts a local
   server on port 8822. An offline machine fails at that step. Nothing pins the
   Apalache version. The version is whatever quint provisions.
2. **A JVM must be on `PATH`.** `devbox` ships `jdk@25`. The recorded run used
   the host's OpenJDK 21 because it was launched outside `devbox run`.
3. **Bound only.** `--max-steps=10` took 180 s. Each added step widens the
   symbolic search and costs more. There is no measured curve beyond this point.
4. **The `devbox` `quint` binary is 0.33.0 and cannot parse `invariant`.**
   `quint@0.33.0 typecheck formalism/session.qnt` fails with `extraneous input
   'invariant'`. `formalism/verify.sh` already calls quint 0.35.0 through `npx`,
   which parses the file, so use `devbox run verify:formal` rather than the
   pinned binary for these specs.
5. **Logs are local.** Apalache writes `_apalache-out/` in the repository root.
   That directory is gitignored. Keep a run's `run.txt` when a result needs an audit trail.

## Reproducing

```sh
devbox run verify:formal   # sampled invariants, fast, no Apalache
npx --yes @informalsystems/quint@0.35.0 verify formalism/session.qnt \
  --main=session --step=step --max-steps=10   # bounded symbolic check
```

Raise `--max-steps` before treating the bounded result as evidence for longer
traces. Record the bound with every result. A green `No violation found` at ten
steps is not a proof at twenty.
