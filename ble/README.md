# auuki-ble

Trainer power for the native service: a typed connection machine, pure
FTMS/FEC/CPS codecs, and a blocking power source the service can pump.

## Library and test layout

    cargo test -p auuki-ble            # pure codec and machine tests, no hardware
    cargo test -p auuki-service        # includes tests/live_power.rs and tests/radio.rs

`service/tests/live_power.rs` is the seam test: real FTMS Indoor Bike Data bytes,
decoded, fed through `Event::PowerSample` into the real session reducer. Four
zero-power seconds must end in `Paused` with `has_been_auto_paused` set.

`service/tests/radio.rs` drives the service's trainer thread through a scripted
adapter: connect, power samples, a dropout that reconnects, and an intentional
disconnect that does not.

## Wiring a radio into the session

    // Ask the adapter what it sees, then connect to one id.
    let devices = TrainerRadio::scan(Duration::from_secs(10))?;
    let (mut trainer, connection) = TrainerRadio::connect(&devices[0].id, Duration::from_secs(5))?;
    pump_samples(&mut trainer, |sample| {
        let _ = inbox.send(CoreMsg::PowerSample(sample.watts.into()));
    })?;

`pump_samples` returns at most one sample per second, whether the trainer
notifies at 1 Hz or 4 Hz. `next_sample_within(wait)` is the bounded read the
service's trainer thread uses so it can service a disconnect request while the
trainer is quiet. On disconnect, run the machine's effects in order: `reset()`,
then the service stop effects, then `close()`.

## The `radio` feature

`cargo check -p auuki-ble --features radio` compiles the btleplug transport on
Linux, Android (JNI), macOS and iOS (CoreBluetooth). On Linux it needs
`pkg-config` and `libdbus-1` development files at build time; `devbox.json` pins
`dbus@1.16.4` (out and dev outputs) and `pkg-config@0.29.2`, so inside the dev
shell the feature builds with no extra environment:

    devbox run -- cargo check -p auuki-ble --features radio --all-targets      # passes
    devbox run -- cargo check -p auuki-service --features radio --all-targets  # passes

`auuki-service` exposes the same feature and uses it to spawn the real trainer
thread. It stays off by default so a plain workspace build needs no Bluetooth
headers.

Nothing in this crate is verified against a physical trainer. There is no fake
radio in the default build: `SimulatedPowerSource` is a labelled script, and
`TrainerRadio` is real code that has only been type-checked.

## Divergences from the JavaScript reference, on purpose

- **FEC page 51 (track resistance).** `src/ble/fec/messages.js` adds
  `offset / resolution` to the grade (200 / 0.01 = 20000), which overflows the
  field below about -2%. ANT+ FE-C defines `grade * 100 + 200`; this port does
  that. See `src/fec/pages.rs`.
- **Disconnect order.** `src/ble/connectable.js` resets the trainer first and
  then stops notifications (commits 6ee9082 and 23f02c8). The machine emits
  `ResetTrainer`, then `StopService` per service, then `DisconnectGatt`;
  `device.rs` asserts that order, and the service's `Disconnect` reason keeps a
  dropout from ever being written to.
- **Selection by id, not by name.** The JS reference requests a device from a
  chooser and can watch advertisements for it. A native service needs a stable
  handle it can reconnect to, so `TrainerRadio::scan` lists `DeviceInfo { id, name }`
  and `connect` takes the id.
- **CPS cadence.** Not derived. The JS needs `RevsOverTime` plus
  `RateAdjuster`; FTMS trainers send cadence directly, so the trainer path does
  not depend on it. Raw crank fields are exposed.
- **Race Controller opcodes.** The PWA compares a one-character string against
  numeric opcodes, so its decoder never matches. This port reads byte opcodes
  0x07 (buttons) and 0x15 (idle), and keeps the PWA's zero-means-pressed offsets.
- **OpenBikeControl mapping.** The decoder reports every button; only paddles,
  difficulty, pause/resume, skip/lap, gear pick and mode change become session
  commands. Menu, steering, brake and camera have no native ride action yet.
- **Race Controller mapping.** Plus and minus step the active target, through the
  same helper as the OpenBikeControl paddles. The PWA decodes the pod's button
  frame but maps it to nothing, and the pod reports only those two buttons.
  Stepping the active target follows from the controls the pod exposes and invents
  no virtual gear semantics.

## Not ported yet

Battery-level decode and the FTMS status characteristic. Setup plans mention
battery and heart rate only so the disconnect order matches what was started.

OpenBikeControl button frames decode into pressed/released/value messages and
the service maps the ride-relevant ones to target steps, pause/resume, mode
changes and laps.

## Race Controller (Zwift Play / Click) handshake and keys

The PWA left this stubbed (`Crypto` is empty and the measurement decoder is
broken), so the protocol was implemented from the public reverse-engineering
write-up and cross-checked against an independent Python implementation:

- ECDH over NIST P-256;
- the app writes `"RideOn" 0x01 0x02 || app_public` to the Control Point
  (`00000003-19ca-4651-86e5-fa29dcdd09d1`);
- the device indicates `"RideOn" 0x00 0x09 || device_public` (sometimes
  `0x01 0x03`) on the Response characteristic;
- HKDF-SHA256 with salt `device_public || app_public` yields 36 bytes
  (32-byte AES key plus 4-byte nonce prefix);
- frames are `counter_le(4) || AES-256-CCM(ciphertext || tag(4))` with the
  nonce `nonce_prefix || counter_le`.

Production generates a fresh key pair per session. A key pair is never stored,
so there is nothing secret to ship. For deterministic packet captures and tests,
pin the app scalar at build time:

```sh
AUUKI_RCS_KEY_HEX=$(scripts/rcs-key.sh gen) scripts/build-android-apk.sh arm64-v8a
```

`AUUKI_RCS_KEY_HEX` is 64 hex characters (a 32-byte P-256 scalar). `build.rs`
validates it, writes it into the crate's `OUT_DIR`, and a malformed value fails
the build. Tests use the generic `rcs_crypto::GENERIC_TEST_KEY` and the
independently generated vectors; never ship that key.

`scripts/rcs-key.sh gen` prints a random key and `scripts/rcs-key.sh test`
prints the generic test key.
