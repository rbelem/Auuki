# Glossary

This is the project's domain vocabulary. Terms here are implementation-free: they name concepts, not modules, types or files.

## Ride

A single indoor training session, from the moment recording starts to the moment it stops. A ride is not the same as a `Session`: a Session is the mutable state of the ride while it is in progress (stopped/started/paused), whereas the ride is the whole activity including its recorded output.

## Recording

The act of writing a ride to a FIT file. Recording is started and stopped by the ride's state; a ride may exist without any recording output when no FIT destination is configured.

## Device

A physical BLE peripheral the rider pairs with the app. A device is distinct from a UI tile that displays it and from the connection state that tracks it.

## Role

What a device is for, inferred from the services it advertises — never from its name. A role is an advertised capability, not a promise that the app can connect to it: a role for which no measurement codec exists can be discovered and labelled but not used.

## Role link

A live, read-only connection to one device for one role. Each role link is independent and carries exactly one input stream: a measurement, or button reports when the role is a controller. A role link is not retried when it drops: the rider is told and decides what to do.

## Trainer channel

The single, privileged connection to a controllable trainer. Unlike a role link, the trainer channel owns control writes and is retried with bounded backoff when it drops. An intentional disconnect is never retried.

## Sample

One second of ride data: power plus any companion metrics that arrived with it. A sample is the unit consumed by the state machine's counters and is distinct from the wire-level metrics snapshot and the FIT record.

## Metrics

The current set of ride numbers shown to the rider, resolved from whichever role links and trainer readings are live. Metrics are a projection for display and recording, not a connection.

## Activity

The finished FIT file of a stopped ride. The activity belongs to the service, which writes it under private storage; a client only copies its bytes to a destination the rider chooses.

---

Terms added during the native-migration grill. Add a term only when the group has agreed on its meaning; do not use this file as a spec or scratch pad.
