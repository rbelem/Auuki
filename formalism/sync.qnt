// Cloud sync state machine for Auuki.
// Mirrors service/src/sync/state.rs: one auth state and one upload outcome per service,
// plus the upload-request rule that reads the FIT generation at send time.
//
// The upload-race fix (commit dbe6bc8) is structural in Rust: the reducer emits a path, not
// bytes, and the provider rereads that path when it builds the request. This model records
// the generation read by each send (sentGeneration) and asserts it never runs ahead of the
// on-disk file. The byte-level behavior is covered by service/tests/sync_intervals.rs.
//
// Every action assigns every variable so Quint's effect checker sees one update set across
// the nondeterministic step. An action whose guard fails leaves both services unchanged,
// matching the Rust reducer.
module sync {
  type Service = Strava | Intervals
  type AuthState = Disconnected | Connecting | Connected | Failed
  type UploadState = None | Loading | Success | Fail

  var stravaAuth: AuthState
  var intervalsAuth: AuthState
  var stravaUpload: UploadState
  var intervalsUpload: UploadState
  // The on-disk FIT generation. editFit bumps it.
  var fitGeneration: int
  // The generation the most recent send read. -1 before any upload.
  var sentGeneration: int
  // One queue entry per in-flight upload. A rate limit must not decrement it.
  var queued: int
  var stravaBackoffs: int
  var intervalsBackoffs: int

  pure def canConnect(auth: AuthState): bool =
    not (auth == Connected or auth == Connecting)

  pure def canUpload(auth: AuthState, upload: UploadState): bool =
    auth == Connected and upload != Loading

  pure def serviceCanConnect(s: Service, sa: AuthState, ia: AuthState): bool =
    if (s == Strava) canConnect(sa) else canConnect(ia)

  pure def serviceCanUpload(s: Service, sa: AuthState, su: UploadState,
                            ia: AuthState, iu: UploadState): bool =
    if (s == Strava) canUpload(sa, su) else canUpload(ia, iu)

  pure def serviceIsLoading(s: Service, su: UploadState, iu: UploadState): bool =
    if (s == Strava) su == Loading else iu == Loading

  action init = all {
    stravaAuth' = Disconnected,
    intervalsAuth' = Disconnected,
    stravaUpload' = None,
    intervalsUpload' = None,
    fitGeneration' = 0,
    sentGeneration' = -1,
    queued' = 0,
    stravaBackoffs' = 0,
    intervalsBackoffs' = 0,
  }

  action connect(s: Service): bool = all {
    stravaAuth' = if (s == Strava and serviceCanConnect(s, stravaAuth, intervalsAuth))
                    Connecting else stravaAuth,
    intervalsAuth' = if (s == Intervals and serviceCanConnect(s, stravaAuth, intervalsAuth))
                       Connecting else intervalsAuth,
    stravaUpload' = if (s == Strava and serviceCanConnect(s, stravaAuth, intervalsAuth))
                      None else stravaUpload,
    intervalsUpload' = if (s == Intervals and serviceCanConnect(s, stravaAuth, intervalsAuth))
                         None else intervalsUpload,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    queued' = queued,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  action connected(s: Service): bool = all {
    stravaAuth' = if (s == Strava and stravaAuth == Connecting) Connected else stravaAuth,
    intervalsAuth' = if (s == Intervals and intervalsAuth == Connecting) Connected else intervalsAuth,
    stravaUpload' = stravaUpload,
    intervalsUpload' = intervalsUpload,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    queued' = queued,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  action connectFail(s: Service): bool = all {
    stravaAuth' = if (s == Strava and stravaAuth == Connecting) Failed else stravaAuth,
    intervalsAuth' = if (s == Intervals and intervalsAuth == Connecting) Failed else intervalsAuth,
    stravaUpload' = stravaUpload,
    intervalsUpload' = intervalsUpload,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    queued' = queued,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  action disconnect(s: Service): bool = all {
    stravaAuth' = if (s == Strava and (stravaAuth != Disconnected or stravaUpload != None))
                    Disconnected else stravaAuth,
    intervalsAuth' = if (s == Intervals and (intervalsAuth != Disconnected or intervalsUpload != None))
                       Disconnected else intervalsAuth,
    stravaUpload' = if (s == Strava and (stravaAuth != Disconnected or stravaUpload != None))
                      None else stravaUpload,
    intervalsUpload' = if (s == Intervals and (intervalsAuth != Disconnected or intervalsUpload != None))
                         None else intervalsUpload,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    queued' = if (s == Strava and stravaUpload == Loading) queued - 1
              else if (s == Intervals and intervalsUpload == Loading) queued - 1
              else queued,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  // A ride file changes. The next send reads the new generation.
  action editFit = all {
    stravaAuth' = stravaAuth,
    intervalsAuth' = intervalsAuth,
    stravaUpload' = stravaUpload,
    intervalsUpload' = intervalsUpload,
    fitGeneration' = fitGeneration + 1,
    sentGeneration' = sentGeneration,
    queued' = queued,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  // Requesting an upload reads the current generation in the same step. There is no
  // action that sends a cached generation: that is the historical bug, removed.
  action upload(s: Service): bool = all {
    stravaUpload' = if (s == Strava and serviceCanUpload(s, stravaAuth, stravaUpload,
                                                        intervalsAuth, intervalsUpload))
                      Loading else stravaUpload,
    intervalsUpload' = if (s == Intervals and serviceCanUpload(s, stravaAuth, stravaUpload,
                                                               intervalsAuth, intervalsUpload))
                         Loading else intervalsUpload,
    sentGeneration' = if (serviceCanUpload(s, stravaAuth, stravaUpload,
                                           intervalsAuth, intervalsUpload))
                        fitGeneration else sentGeneration,
    queued' = if (serviceCanUpload(s, stravaAuth, stravaUpload, intervalsAuth, intervalsUpload))
                queued + 1 else queued,
    stravaAuth' = stravaAuth,
    intervalsAuth' = intervalsAuth,
    fitGeneration' = fitGeneration,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  action success(s: Service): bool = all {
    stravaUpload' = if (s == Strava and stravaUpload == Loading) Success else stravaUpload,
    intervalsUpload' = if (s == Intervals and intervalsUpload == Loading) Success else intervalsUpload,
    queued' = if (serviceIsLoading(s, stravaUpload, intervalsUpload)) queued - 1 else queued,
    stravaAuth' = stravaAuth,
    intervalsAuth' = intervalsAuth,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  action uploadFail(s: Service): bool = all {
    stravaUpload' = if (s == Strava and stravaUpload == Loading) Fail else stravaUpload,
    intervalsUpload' = if (s == Intervals and intervalsUpload == Loading) Fail else intervalsUpload,
    queued' = if (serviceIsLoading(s, stravaUpload, intervalsUpload)) queued - 1 else queued,
    stravaAuth' = stravaAuth,
    intervalsAuth' = intervalsAuth,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    stravaBackoffs' = stravaBackoffs,
    intervalsBackoffs' = intervalsBackoffs,
  }

  // A 429 keeps the upload in flight and the queue entry alive; only the backoff count grows.
  action rateLimit(s: Service): bool = all {
    stravaBackoffs' = if (s == Strava and stravaUpload == Loading)
                        stravaBackoffs + 1 else stravaBackoffs,
    intervalsBackoffs' = if (s == Intervals and intervalsUpload == Loading)
                           intervalsBackoffs + 1 else intervalsBackoffs,
    stravaAuth' = stravaAuth,
    intervalsAuth' = intervalsAuth,
    stravaUpload' = stravaUpload,
    intervalsUpload' = intervalsUpload,
    fitGeneration' = fitGeneration,
    sentGeneration' = sentGeneration,
    queued' = queued,
  }

  action step = any {
    connect(Strava), connect(Intervals),
    connected(Strava), connected(Intervals),
    connectFail(Strava), connectFail(Intervals),
    disconnect(Strava), disconnect(Intervals),
    editFit,
    upload(Strava), upload(Intervals),
    success(Strava), success(Intervals),
    uploadFail(Strava), uploadFail(Intervals),
    rateLimit(Strava), rateLimit(Intervals),
  }

  pure def loading(u: UploadState): int = if (u == Loading) 1 else 0

  // `val` rather than `invariant`: the commit hook typechecks with the pinned Quint 0.33,
  // which cannot parse the newer keyword. 0.35 accepts `val` as an invariant too.

  // An upload is in flight only while its service is connected.
  val uploadNeedsConnection =
    (stravaUpload != Loading or stravaAuth == Connected)
    and (intervalsUpload != Loading or intervalsAuth == Connected)

  val disconnectedNotLoading =
    not (stravaAuth == Disconnected and stravaUpload == Loading)
    and not (intervalsAuth == Disconnected and intervalsUpload == Loading)

  // A rate limit keeps Loading, so the queue entry survives the backoff.
  val loadingMatchesQueue =
    loading(stravaUpload) + loading(intervalsUpload) == queued

  val queuedBounds = queued >= 0 and queued <= 2

  // A send reads the generation that was on disk in that step, never an older cache.
  val sentNeverAhead = sentGeneration >= -1 and sentGeneration <= fitGeneration
}
