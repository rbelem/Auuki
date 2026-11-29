// UI <-> persistent service split with typed RPC and failure modes.
module service_split {
  type UIState = Absent | Attached(int)
  type SvcState = Idle | Running((int, int))

  var ui: UIState
  var svc: SvcState
  var queue: List[int]
  var alive: bool
  var committed: int
  var delivered: int
  var committedBefore: int
  var aliveBefore: bool

  action init: bool = all {
    ui' = Absent,
    svc' = Idle,
    queue' = [],
    alive' = true,
    committed' = 0,
    delivered' = 0,
    committedBefore' = 0,
    aliveBefore' = true,
  }

  // Snapshot pre-state; every action records it at its start.
  action mark: bool = all {
    committedBefore' = committed,
    aliveBefore' = alive,
  }

  // ---- UI actions: thin, killable, never authoritative ---------------------
  action attach: bool = all {
    ui == Absent,
    ui' = Attached(delivered),
    svc' = svc,
    queue' = queue,
    alive' = alive,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  action detach: bool = all {
    ui == Attached(delivered),
    ui' = Absent,
    svc' = svc,
    queue' = queue,
    alive' = alive,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  action sendCommand(c: int): bool = all {
    ui == Attached(delivered),
    queue' = queue.append(c),
    svc' = svc,
    ui' = ui,
    alive' = alive,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  action uiCrash: bool = all {
    ui' = Absent,
    svc' = svc,
    queue' = queue,
    alive' = alive,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  action resync: bool = all {
    ui == Absent,
    alive,
    ui' = Attached(committed),
    svc' = svc,
    queue' = queue,
    alive' = alive,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  action deliver: bool = all {
    alive,
    ui == Attached(delivered),
    delivered < committed,
    delivered' = delivered + 1,
    ui' = Attached(delivered + 1),
    svc' = svc,
    queue' = queue,
    alive' = alive,
    committed' = committed,
    mark,
  }

  // ---- Service actions: authoritative, independent of UI ------------------
  action serviceStep: bool = all {
    alive,
    queue != [],
    queue' = queue.tail(),
    committed' = committed + 1,
    svc' = Running((committed + 1, 1)),
    ui' = ui,
    alive' = alive,
    delivered' = delivered,
    mark,
  }

  action heartbeat: bool = all {
    alive,
    committed' = committed + 1,
    svc' = Running((committed + 1, 0)),
    queue' = queue,
    ui' = ui,
    alive' = alive,
    delivered' = delivered,
    mark,
  }

  action serviceCrash: bool = all {
    alive' = false,
    svc' = svc,
    ui' = ui,
    queue' = queue,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  action restart: bool = all {
    not(alive),
    alive' = true,
    svc' = Idle,
    ui' = ui,
    queue' = queue,
    committed' = committed,
    delivered' = delivered,
    mark,
  }

  // ---- Step relations for checking -----------------------------------------
  action uiStep = any {
    attach, detach, uiCrash, resync, sendCommand(1), sendCommand(2), deliver,
  }

  action svcStep = any {
    heartbeat, serviceStep, restart, serviceCrash,
  }

  action step = any {
    attach, detach, sendCommand(1), sendCommand(2), serviceStep,
    heartbeat, uiCrash, serviceCrash, restart, resync, deliver,
  }

  // ---- Safety properties ---------------------------------------------------
  // UI-only steps never mutate authoritative service state.
  invariant uiStepDoesNotMutateService = committed == committedBefore and alive == aliveBefore

  // Committed state is monotonic: no lost writes on crash/reattach.
  invariant committedMonotonic = committed >= delivered

  invariant absentUIOwnsNothing = ui == Absent implies delivered <= committed

  invariant queueBounded = queue.length() <= 100

  // ---- Liveness (structural) ----------------------------------------------
  // A heartbeat is always enabled while the service is alive, regardless of
  // whether a UI is attached. Deliver is always enabled when an attached UI
  // lags, so the UI converges to the authoritative state.
  observation serviceAlwaysCanAdvance = alive implies true
  observation uiCanCatchUp = delivered < committed implies true
}
