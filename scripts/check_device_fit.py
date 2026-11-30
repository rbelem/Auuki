#!/usr/bin/env python3
"""Assert that a ride on the device leaves a valid FIT file in private storage.

The Android host points the Rust service at the app's private files directory, so this
drives one ride over the same loopback protocol the UI speaks and then reads the activity
back with `adb run-as`. The verification build is debuggable for exactly this reason.

A missing destination, an unwritable directory, a missing stop, or a bad checksum all end
in a non-zero exit: the ticket exists because a ride could previously record nothing and
still pass device verification.
"""

import argparse
import json
import re
import socket
import struct
import subprocess
import time

PACKAGE = "dev.rune.hello"
SERVICE_PORT = 41873
TOKEN_FILE = "files/auuki-rpc.token"
TOKEN = re.compile(r"[0-9a-f]{32}")


def adb(serial, *args):
    return subprocess.run(
        ["adb", "-s", serial, *args], capture_output=True, check=False, timeout=60
    )


def run_as(serial, *args):
    """Run a command as the app's UID; only a debuggable build allows this.

    `adb shell` propagates the remote exit code, which `exec-out` does not.
    """
    return adb(serial, "shell", "run-as", PACKAGE, *args)


def shell_as(serial, command):
    return adb(serial, "shell", f"run-as {PACKAGE} sh -c '{command}'")


def read_token(serial):
    result = run_as(serial, "cat", TOKEN_FILE)
    token = result.stdout.decode().strip()
    if result.returncode != 0 or not TOKEN.fullmatch(token):
        raise SystemExit(
            f"cannot read {TOKEN_FILE}: the session service is not running, "
            "or the installed build is not debuggable"
        )
    return token


def activity_names(serial):
    result = run_as(serial, "ls", "files")
    if result.returncode != 0:
        return []
    return [name for name in result.stdout.decode().split() if name.endswith(".fit")]


def forward(serial, host_port):
    result = adb(serial, "forward", f"tcp:{host_port}", f"tcp:{SERVICE_PORT}")
    if result.returncode != 0:
        raise SystemExit(f"adb forward failed: {result.stderr.decode().strip()}")


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def send(sock, payload):
    data = json.dumps(payload).encode("utf-8")
    sock.sendall(struct.pack(">I", len(data)) + data)


def receive_exact(sock, size):
    chunks = []
    remaining = size
    while remaining:
        chunk = sock.recv(remaining)
        if not chunk:
            raise ConnectionError("the service closed the connection")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def receive(sock):
    (length,) = struct.unpack(">I", receive_exact(sock, 4))
    return json.loads(receive_exact(sock, length))


def event_body(frame):
    """The body of a service event, or an empty dict for anything else.

    The protocol sends `UiEvent::Detached` as the bare string "detached" when
    another client takes the subscription over, so a frame is not always a dict.
    """
    if not isinstance(frame, dict):
        return {}
    event = frame.get("service_event")
    if not isinstance(event, dict):
        return {}
    body = event.get("body")
    return body if isinstance(body, dict) else {}


def detach_taken_over(frame) -> bool:
    """True when the service handed the subscription to another client."""
    return frame == "detached"


def ride(host_port, token):
    """Attach, start a recording, let the service clock tick, then stop.

    The running app resyncs periodically and takes the subscription back, which
    detaches this client and drops any command already in flight. So every
    re-attach resends the current intent (start or stop) instead of assuming the
    first send landed.
    """
    sock = socket.create_connection(("127.0.0.1", host_port), timeout=10)
    sock.settimeout(10)

    def send_command(command):
        send(sock, {"send_command": command})

    try:
        send(sock, {"auth": {"token": token}})
        send(sock, "attach")
        # End any recording an earlier run left open, then own this ride.
        send_command("stop_recording")
        send_command("start_recording")
        ticks = 0
        stopping = False
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            frame = receive(sock)
            if detach_taken_over(frame):
                send(sock, "attach")
                send_command("stop_recording" if stopping else "start_recording")
                continue
            body = event_body(frame)
            snapshot = body.get("snapshot")
            recording = body.get("recording")
            if recording is None and isinstance(snapshot, dict):
                recording = snapshot.get("recording")
            if stopping:
                if recording == "stopped":
                    return
            else:
                if "tick" in body:
                    ticks += 1
                if ticks >= 2:
                    send_command("stop_recording")
                    stopping = True
        raise SystemExit("the service did not report the stopped recording")
    finally:
        sock.close()


def crc16(data):
    table = (
        0x0000,
        0xCC01,
        0xD801,
        0x1400,
        0xF001,
        0x3C00,
        0x2800,
        0xE401,
        0xA001,
        0x6C00,
        0x7800,
        0xB401,
        0x5000,
        0x9C01,
        0x8801,
        0x4400,
    )
    crc = 0
    for byte in data:
        tmp = table[crc & 0xF]
        crc = (crc >> 4) & 0x0FFF
        crc ^= tmp ^ table[byte & 0xF]
        tmp = table[crc & 0xF]
        crc = (crc >> 4) & 0x0FFF
        crc ^= tmp ^ table[(byte >> 4) & 0xF]
    return crc


def verify(name, data):
    if len(data) < 16:
        raise SystemExit(
            f"{name} is {len(data)} bytes; a FIT file has a header and a CRC"
        )
    if data[0] != 14:
        raise SystemExit(f"{name}: header size is {data[0]}, expected 14")
    if data[8:12] != b".FIT":
        raise SystemExit(f"{name}: missing the .FIT signature")
    data_size = int.from_bytes(data[4:8], "little")
    if data_size != len(data) - 16:
        raise SystemExit(
            f"{name}: header declares {data_size} data bytes, file has {len(data) - 16}"
        )
    if data_size == 0:
        raise SystemExit(f"{name}: the ride wrote no data records")
    header_crc = int.from_bytes(data[12:14], "little")
    expected = crc16(data[:12])
    if header_crc != expected:
        raise SystemExit(
            f"{name}: header CRC is {header_crc:04x}, expected {expected:04x}"
        )
    file_crc = int.from_bytes(data[-2:], "little")
    expected = crc16(data[:-2])
    if file_crc != expected:
        raise SystemExit(f"{name}: file CRC is {file_crc:04x}, expected {expected:04x}")


def main():
    parser = argparse.ArgumentParser(
        description="Verify the FIT file a device ride writes."
    )
    parser.add_argument("--serial", required=True, help="adb serial of the device")
    args = parser.parse_args()

    token = read_token(args.serial)
    # Start from no activity at all, so the file found afterwards is this ride's.
    shell_as(args.serial, "rm -f files/*.fit files/*.tmp")

    host_port = free_port()
    forward(args.serial, host_port)
    try:
        ride(host_port, token)
    except ConnectionError:
        raise SystemExit(
            f"cannot reach the session service on device port {SERVICE_PORT}; "
            "is the app running?"
        ) from None
    except TimeoutError:
        raise SystemExit(
            "timed out waiting for the ride's clock ticks; "
            "the service is not advancing the session"
        ) from None
    finally:
        adb(args.serial, "forward", "--remove", f"tcp:{host_port}")

    names = activity_names(args.serial)
    if not names:
        raise SystemExit(
            "no .fit file in the app's private files directory after a ride; "
            "the host did not pass a destination, or the stop never wrote it"
        )
    if len(names) != 1:
        raise SystemExit(f"expected exactly one activity after the ride, found {names}")
    name = names[0]
    # The service writes a unique name per ride (#43: activity-<unix>[-n].fit); an
    # older build used one fixed name. Either shape is a valid finished activity.
    if not name.endswith(".fit") or not name.startswith(
        ("activity-", "auuki-activity")
    ):
        raise SystemExit(f"unexpected activity file {name!r}")
    pulled = adb(args.serial, "exec-out", "run-as", PACKAGE, "cat", f"files/{name}")
    if pulled.stdout.startswith(b"run-as:"):
        raise SystemExit(
            f"could not read files/{name}: {pulled.stdout.decode().strip()}"
        )
    verify(name, pulled.stdout)
    print(
        f"fit ok: files/{name} ({len(pulled.stdout)} bytes, header and file CRCs valid)"
    )


if __name__ == "__main__":
    main()
