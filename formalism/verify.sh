#!/usr/bin/env bash
# Reproducible model checking for the Auuki native migration.
# Runs inside devbox: devbox run verify:formal
set -euo pipefail
QUINT="${QUINT:-npx --yes @informalsystems/quint@0.35.0}"

echo "== session.qnt: typecheck + invariants =="
$QUINT typecheck formalism/session.qnt
$QUINT run formalism/session.qnt --main=session --step=step \
  --invariants=testWorkoutNeverAutoPauses noDuplicateWorkoutStart validStatePair \
  slopeImpliesSim autoStartLatched counterBounds stopResetsWorkout \
  --max-steps=20 --max-samples=500 --verbosity=1

echo "== service_split.qnt: typecheck =="
$QUINT typecheck formalism/service_split.qnt

echo "== service_split.qnt: general safety (full step) =="
$QUINT run formalism/service_split.qnt --main=service_split --step=step \
  --invariants=committedMonotonic absentUIOwnsNothing queueBounded \
  --max-steps=20 --max-samples=1000 --verbosity=1

echo "== service_split.qnt: UI never mutates service (uiStep) =="
$QUINT run formalism/service_split.qnt --main=service_split --step=uiStep \
  --invariants=uiStepDoesNotMutateService \
  --max-steps=20 --max-samples=500 --verbosity=1

echo "== sync.qnt: typecheck =="
$QUINT typecheck formalism/sync.qnt

echo "== sync.qnt: auth/upload/queue invariants =="
$QUINT run formalism/sync.qnt --main=sync --step=step \
  --invariants=uploadNeedsConnection disconnectedNotLoading loadingMatchesQueue queuedBounds sentNeverAhead \
  --max-steps=20 --max-samples=1000 --verbosity=1

echo "ALL FORMAL CHECKS PASSED"
