# ADR-0003: Protected credentials are an app-private 0600 file behind a trait

- Status: Accepted
- Date: 2026-11-30

## Context

Ticket #17 asks for a platform-protected credential store for Strava tokens and the
Intervals.icu API key. Two options were on the table: an Android Keystore-backed adapter (JNI
into `EncryptedSharedPreferences` or a Keystore-wrapped key), or the existing
`FileCredentialStore` pointed at the app's private files directory.

The service is not Android-only. The same `auuki-service` core runs on desktop, in tests and
inside the Android app process. Any store must satisfy the `CredentialStore` trait so the
sync shell never learns which platform it runs on.

## Decision

Use `FileCredentialStore` for all platforms. On Android the host sets
`AUUKI_CREDENTIALS_DIR` to `filesDir/credentials`:

- the directory is created 0700 and each credential file 0600;
- a load refuses a file whose permission bits widened;
- a save writes a sibling temp file and renames it, so a crash leaves the old bundle or the
  new one, never half a secret;
- every secret type has a redacting `Debug`, so a log line cannot print a token.

Android's per-app sandbox already prevents another app's UID from reading `filesDir`, and
the file mode blocks a wider leak if the directory is shared. A Keystore adapter would add
hardware-backed encryption at rest against offline extraction of a rooted device or a backup;
that threat is outside this ticket's acceptance criteria and would add JNI to the service.

## Consequences

- No JNI and no Android API in the service crate; the desktop and test paths use the same
  implementation.
- A later Keystore adapter implements the same trait and replaces the construction in
  `sync::runtime::spawn`; nothing else changes.
- Android backups are off (`android:allowBackup="false"`), so the credential directory
  cannot be copied off-device by the backup transport. Treat a root-capable attacker as
  outside the model until an adapter lands.
- Tokens remain absent from the wire snapshot, the UI and logs; the redaction tests in
  `service/tests/sync_credentials.rs` and `service/tests/sync_strava.rs` are the guard.
