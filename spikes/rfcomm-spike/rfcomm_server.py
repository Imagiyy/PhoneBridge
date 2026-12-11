#!/usr/bin/env python3
import hashlib
import socket
import sys
import threading
import time

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

SERVICE_UUID = "7e3c9f10-4b2a-4d6e-9c1f-2a4b6c8d0e1f"
PROFILE_PATH = "/com/phonebridge/spike/rfcomm_profile"
PAYLOAD_BYTES = 1024 * 1024  # 1 MiB


def recv_exact(sock: socket.socket, n: int) -> bytes:
    chunks = []
    remaining = n
    while remaining > 0:
        data = sock.recv(min(65536, remaining))
        if not data:
            raise EOFError(f"EOF with {remaining} bytes remaining")
        chunks.append(data)
        remaining -= len(data)
    return b"".join(chunks)


def run_benchmark(raw_fd: int, device_path: str) -> None:
    sock = socket.socket(socket.AF_BLUETOOTH, socket.SOCK_STREAM, socket.BTPROTO_RFCOMM, fileno=raw_fd)
    sock.setblocking(True)
    try:
        print(f"[rfcomm] Connected from {device_path}, starting 1 MiB two-way test...", flush=True)

        # 1. Phone -> Laptop (1 MiB)
        t0 = time.monotonic()
        rx = recv_exact(sock, PAYLOAD_BYTES)
        rx_dt = time.monotonic() - t0
        rx_hash = hashlib.sha256(rx).hexdigest()[:16]
        rx_kib_s = (PAYLOAD_BYTES / 1024.0) / rx_dt
        print(
            f"[rfcomm] Phone->Laptop: {len(rx)} bytes in {rx_dt:.3f}s "
            f"({rx_kib_s:.1f} KiB/s, sha256={rx_hash}...)",
            flush=True,
        )
        sock.sendall(f"RX_OK {rx_hash}\n".encode())

        # 2. Laptop -> Phone (1 MiB in small chunks to observe RFCOMM flow control)
        tx = bytes((i & 0xFF) for i in range(PAYLOAD_BYTES))
        tx_hash = hashlib.sha256(tx).hexdigest()[:16]
        t1 = time.monotonic()
        sent = 0
        chunk_size = 4096
        while sent < PAYLOAD_BYTES:
            n = sock.send(tx[sent : sent + chunk_size])
            if n <= 0:
                raise EOFError("RFCOMM send returned 0")
            sent += n
            if sent % (256 * 1024) == 0 or sent == PAYLOAD_BYTES:
                print(f"[rfcomm] Laptop->Phone sent {sent // 1024}/1024 KiB ({time.monotonic() - t1:.2f}s)", flush=True)
        ack = sock.recv(256).decode(errors="replace").strip()
        tx_dt = time.monotonic() - t1
        tx_kib_s = (PAYLOAD_BYTES / 1024.0) / tx_dt
        print(
            f"[rfcomm] Laptop->Phone: {len(tx)} bytes in {tx_dt:.3f}s "
            f"({tx_kib_s:.1f} KiB/s, tx_sha256={tx_hash}..., phone_ack={ack})",
            flush=True,
        )
    except Exception as e:
        print(f"[rfcomm] Error during benchmark: {e}", file=sys.stderr, flush=True)
    finally:
        sock.close()


class RfcommProfile(dbus.service.Object):
    @dbus.service.method("org.bluez.Profile1", in_signature="", out_signature="")
    def Release(self):
        print("[rfcomm] Profile released", flush=True)

    @dbus.service.method("org.bluez.Profile1", in_signature="oha{sv}", out_signature="")
    def NewConnection(self, device, fd, properties):
        raw_fd = fd.take()
        print(f"[rfcomm] NewConnection from {device} (fd={raw_fd})", flush=True)
        threading.Thread(target=run_benchmark, args=(raw_fd, str(device)), daemon=True).start()

    @dbus.service.method("org.bluez.Profile1", in_signature="o", out_signature="")
    def RequestDisconnection(self, device):
        print(f"[rfcomm] RequestDisconnection from {device}", flush=True)


def main():
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SystemBus()
    profile = RfcommProfile(bus, PROFILE_PATH)

    manager = dbus.Interface(bus.get_object("org.bluez", "/org/bluez"), "org.bluez.ProfileManager1")
    opts = {
        "Name": "PhoneBridgeRFCOMMSpike",
        "Role": "server",
        "Channel": dbus.UInt16(22),
        "RequireAuthentication": dbus.Boolean(True),
        "RequireAuthorization": dbus.Boolean(False),
    }
    manager.RegisterProfile(PROFILE_PATH, SERVICE_UUID, opts)
    print(f"[rfcomm] Registered BlueZ Profile UUID={SERVICE_UUID} channel=22. Waiting for phone...", flush=True)

    loop = GLib.MainLoop()
    try:
        loop.run()
    except KeyboardInterrupt:
        pass
    finally:
        try:
            manager.UnregisterProfile(PROFILE_PATH)
        except Exception:
            pass


if __name__ == "__main__":
    main()

