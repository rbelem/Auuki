# ADR-0003: Export a finished FIT through the Android save dialog, not a share provider

- Status: Accepted
- Date: 2026-11-30

## Context

Ticket #23 asks the rider to get a finished FIT off the phone. The service writes the file
under the app's private storage (`AUUKI_FIT_PATH`, set by `AuukiService`). Two host surfaces
are possible:

- A `FileProvider` plus an `ACTION_SEND` chooser. The app grants a temporary `content://`
  read URI and the rider picks a share target such as Strava, email, or a file manager.
- The Storage Access Framework, `ACTION_CREATE_DOCUMENT`. The rider picks a destination in
  the system file picker and the app writes the bytes there.

Rune's pinned Android host already implements the second: `Tx::pick_save_file` becomes
`ACTION_CREATE_DOCUMENT` and returns a `FileHandle` backed by a detached file descriptor,
with no path and no app-owned provider.

## Decision

Use Rune's `Tx::pick_save_file` (`ACTION_CREATE_DOCUMENT`) with:

- file name `auuki-activity.fit`
- MIME type `application/vnd.garmin.fit`

The UI reads the finished FIT from the service's private path, writes the same bytes through
the returned `FileHandle`, and keeps the private copy. The path is never rendered, logged, or
passed to the picker as a starting directory. The service publishes the path in the
authenticated snapshot so a client that attaches after the stop can still export the ride.

## Consequences

- No `FileProvider`, `provider_paths.xml`, `grantUriPermissions`, or URI grant lifetime to
  manage; the app declares no share intent and needs no broad storage permission.
- The rider cannot send straight to a share target; cloud upload (ticket #17) covers that.
- Cancelling the picker returns `Ok(None)` and writes nothing, so the private activity stays
  intact.
- Desktop hosts use the same call and show their native save dialog. Headless tests inject a
  `FileHandle` instead, so the copy path is testable without a picker.
