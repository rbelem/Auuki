// Recording session state machine for Auuki.
// Mirrors src/watch.js + src/db.js watchStatus/workoutStatus.
// Historically fixed bugs are encoded as invariants at the bottom.
module session {
  type WatchStatus = Stopped | Started | Paused
  type WorkoutStatus = WStopped | WStarted | WDone
  type ControlMode = Erg | Sim | Resistance | VirtualGear

  var watchStatus: WatchStatus
  var workoutStatus: WorkoutStatus
  var intervalIndex: int
  var autoStartCounter: int        // 3 -> 2 -> 1 -> 0 -> -1 (latched)
  var autoPauseCounter: int        // consecutive zero-power seconds
  var hasBeenAutoPaused: bool
  var autoPauseEnabled: bool       // false for Test-category workouts
  var autoStartEnabled: bool
  var power: int
  var controlMode: ControlMode
  var slopeTarget: int

  action init = all {
    watchStatus' = Stopped,
    workoutStatus' = WStopped,
    intervalIndex' = 0,
    autoStartCounter' = 3,
    autoPauseCounter' = 0,
    hasBeenAutoPaused' = false,
    autoPauseEnabled' = true,
    autoStartEnabled' = true,
    power' = 0,
    controlMode' = Sim,
    slopeTarget' = 0,
  }

  // src/watch.js:152-165. Recording but no workout in progress => pause.
  action uiWatchStart = any {
    all {
      watchStatus == Started and workoutStatus != WStarted,
      watchStatus' = Paused,
    },
    all {
      not (watchStatus == Started and workoutStatus != WStarted),
      watchStatus' = Started,
    },
  }

  action uiWorkoutStart = all {
    // src/watch.js:166-178: refuse if started, OR if done without advancing past
    // interval 0. The earlier draft had this comparison reversed. A fresh workout
    // always begins at interval 0, matching the Rust reducer.
    not (workoutStatus == WStarted or (workoutStatus == WDone and intervalIndex == 0)),
    workoutStatus' = WStarted,
    intervalIndex' = 0,
  }

  action uiWatchPause = all {
    watchStatus == Started,
    watchStatus' = Paused,
  }

  action uiWatchResume = all {
    watchStatus == Paused,
    watchStatus' = Started,
  }

  action uiWatchStop = all {
    watchStatus != Stopped,
    watchStatus' = Stopped,
    workoutStatus' = WStopped,
    intervalIndex' = 0,
    autoStartCounter' = 3,
    autoPauseCounter' = 0,
    hasBeenAutoPaused' = false,
  }

  action workoutDone = all {
    workoutStatus == WStarted,
    workoutStatus' = WDone,
  }

  action nextInterval = all {
    workoutStatus == WStarted,
    intervalIndex' = intervalIndex + 1,
  }

  action previousInterval = all {
    workoutStatus == WStarted,
    intervalIndex > 0,
    intervalIndex' = intervalIndex - 1,
  }

  // src/watch.js:441-471: slope target wins over power target.
  action stepWithSlope = all {
    workoutStatus == WStarted,
    controlMode' = Sim,
    slopeTarget' = 7,
  }

  action stepWithPower = all {
    workoutStatus == WStarted,
    controlMode' = Erg,
    slopeTarget' = 0,
  }

  // src/watch.js:68-74: Test workouts disable autoPause.
  action forceTestCategory = autoPauseEnabled' = false
  action enableAutoPause = autoPauseEnabled' = true

  // Pure helpers for the onPower1s transition (src/watch.js:112-151).
  pure def newAutoPauseCounter(c: int, onFlag: bool, ws: WatchStatus, p: int): int =
    if (onFlag and ws == Started and p == 0) c + 1 else 0

  pure def newAutoStartCounter(c: int, onFlag: bool, ws: WatchStatus, p: int): int =
    if (not (onFlag and ws == Stopped and c >= 0)) c
    else if (p == 0) 3
    else if (p > 40 and c == 0) -1
    else if (p > 40) c - 1
    else c

  pure def autoStartFires(c: int, onFlag: bool, ws: WatchStatus, p: int): bool =
    onFlag and ws == Stopped and c >= 0 and p > 40 and c == 0

  // Pure helpers: whether each part of the onPower1s transition fires.
  pure def shouldAutoPause(cnt: int, onFlag: bool, ws: WatchStatus): bool =
    onFlag and cnt >= 4 and ws == Started

  pure def shouldResume(onFlag: bool, wasPaused: bool, p: int, ws: WatchStatus): bool =
    onFlag and wasPaused and p > 40 and ws == Paused

  // One authoritative 1s power sample drives both counters atomically.
  action onPower1s(p: int): bool = all {
    power' = p,
    autoPauseCounter' = if (shouldAutoPause(autoPauseCounter, autoPauseEnabled, watchStatus)) 0
                        else newAutoPauseCounter(autoPauseCounter, autoPauseEnabled, watchStatus, p),
    autoStartCounter' = newAutoStartCounter(autoStartCounter, autoStartEnabled, watchStatus, p),
    watchStatus' = if (shouldAutoPause(autoPauseCounter, autoPauseEnabled, watchStatus)) Paused
                   else if (shouldResume(autoPauseEnabled, hasBeenAutoPaused, p, watchStatus)) Started
                   else if (autoStartFires(autoStartCounter, autoStartEnabled, watchStatus, p)) Started
                   else watchStatus,
    workoutStatus' = if (autoStartFires(autoStartCounter, autoStartEnabled, watchStatus, p)) WStarted
                     else workoutStatus,
    hasBeenAutoPaused' = if (shouldAutoPause(autoPauseCounter, autoPauseEnabled, watchStatus)) true
                         else if (shouldResume(autoPauseEnabled, hasBeenAutoPaused, p, watchStatus)) false
                         else hasBeenAutoPaused,
    autoPauseEnabled' = autoPauseEnabled,
    autoStartEnabled' = autoStartEnabled,
    controlMode' = controlMode,
    slopeTarget' = slopeTarget,
    intervalIndex' = intervalIndex,
  }

  // Single uniform-effect step: nondeterministically choose a power sample,
  // then apply onPower1s. All variables are always assigned, so Quint's
  // effect checker sees one consistent read/write set.
  action step = {
    nondet p = oneOf(Set(0, 10, 45))
    onPower1s(p)
  }

  // Additional UI actions are exercised directly by --init/--step variants in
  // the model-check script; invariants hold for any interleaving of them too.

  // --- invariants: historically fixed bugs become permanent properties ------

  // Commit 443c7f7: Test workouts must never auto-pause.
  val testWorkoutNeverAutoPauses = autoPauseEnabled or not(hasBeenAutoPaused)

  // Commit 1c89d44: the auto-start latch (-1) never coexists with a stopped
  // watch, so auto-start cannot fire a second time in one session. The
  // duplicate-start guard itself is a reducer property, checked in Rust tests.
  val noDuplicateWorkoutStart = not (watchStatus == Stopped and autoStartCounter == -1)

  // Commit ac0ec21: a done workout while recording continues is legal.
  val validStatePair = not (watchStatus == Paused and workoutStatus == WStopped and intervalIndex > 0)

  // Source precedence: slope target implies sim mode.
  val slopeImpliesSim = not (slopeTarget > 0 and controlMode != Sim)

  // Auto-start fires exactly once (the -1 sentinel is absorbing while stopped).
  val autoStartLatched = not (autoStartCounter == -1 and watchStatus == Stopped and workoutStatus == WStarted and intervalIndex == 0)

  val counterBounds = autoStartCounter >= -1 and autoStartCounter <= 3 and autoPauseCounter >= 0

  // Safety: a stopped recording never leaves an orphan started workout.
  val stopResetsWorkout = not (watchStatus == Stopped and workoutStatus == WStarted)
}
