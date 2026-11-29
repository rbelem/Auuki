# auuki-ble

Trainer power for the native service: a typed connection machine, pure
FTMS/FEC/CPS codecs, and a blocking power source the service can pump.

## Library and test layout

    cargo test -p auuki-ble            # pure codec and machine tests, no hardware
    cargo test -p auuki-service        # includes tests/live_power.rs

`service/tests/live_power.rs` is the seam test: real FTMS Indoor Bike Data bytes,
decoded, fed through `Event::PowerSample` into the real session reducer. Four
zero-power seconds must end in `Paused` with `has_been_auto_paused` set.

## Wiring a radio into the session

    let (mut trainer, connection) = BtleplugTrainer::connect(&options)?;
    pump_samples(&mut trainer, |sample| {
        let _ = inbox.send(CoreMsg::PowerSample(sample.watts.into()));
    })?;

`pump_samples` returns at most one sample per second, whether the trainer
notifies at 1 Hz or 4 Hz. On disconnect, run the machine's effects in order:
`reset()`, then the service stop effects, then `close()`.

## The `radio` feature

`cargo check -p auuki-ble --features radio` compiles the btleplug transport on
Linux, Android (JNI), macOS and iOS (CoreBluetooth). On Linux it needs
`pkg-config` and `libdbus-1` headers at build time. This repository's
`devbox.json` does not carry them, so the feature is off by default and the
workspace check stays green. The exact environment used to verify the build on
this NixOS machine:

    export PATH=/nix/store/djr4fj9rrsdk39qbfqlhajmpa50fvg7v-pkg-config-0.29.2/bin:$PATH
    export PKG_CONFIG_PATH=/nix/store/cv0s6xg40h52gcwapidpc5q9dy44w2c2-dbus-1.16.2-dev/lib/pkgconfig
    cargo check -p auuki-ble --features radio --all-targets   # passes

Nothing in this crate is verified against a physical trainer. There is no fake
radio in the default build: `SimulatedPowerSource` is a labelled script, and
`BtleplugTrainer` is real code that has only been type-checked.

## Divergences from the JavaScript reference, on purpose

- **FEC page 51 (track resistance).** `src/ble/fec/messages.js` adds
  `offset / resolution` to the grade (200 / 0.01 = 20000), which overflows the
  field below about -2%. ANT+ FE-C defines `grade * 100 + 200`; this port does
  that. See `src/fec/pages.rs`.
- **Disconnect order.** `src/ble/connectable.js` resets the trainer first and
  then stops notifications (commits 6ee9082 and 23f02c8). The machine emits
  `ResetTrainer`, then `StopService` per service, then `DisconnectGatt`;
  `device.rs` asserts that order.
- **CPS cadence.** Not derived. The JS needs `RevsOverTime` plus
  `RateAdjuster`; FTMS trainers send cadence directly, so the trainer path does
  not depend on it. Raw crank fields are exposed.

## Not ported yet

Open Bike Control, Race Controller, SmO2, core temperature, heart-rate and
battery decode, and the FTMS status characteristic. Setup plans mention battery
and heart rate only so the disconnect order matches what was started.
