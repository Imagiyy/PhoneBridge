#!/usr/bin/env python3
"""PhoneBridge Desktop GUI — GTK4 + Libadwaita with unified 3-color palette."""

import json
import os
import socket
import sys
import threading

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk  # noqa: E402

# Unified 3-color format matching the Android Compose app:
# 1. Base obsidian: #0E1116 (elevated card #161B22)
# 2. Ink off-white: #F1F5F9
# 3. Accent teal-cyan: #2DD4BF
CSS = """
window, .background {
    background-color: #0E1116;
    color: #F1F5F9;
}
headerbar {
    background-color: #161B22;
    color: #F1F5F9;
    border-bottom: 1px solid rgba(45, 212, 191, 0.25);
}
.pb-card {
    background-color: #161B22;
    color: #F1F5F9;
    border: 1px solid rgba(45, 212, 191, 0.28);
    border-radius: 12px;
    padding: 14px;
}
.pb-accent {
    color: #2DD4BF;
    font-weight: 700;
}
.pb-muted {
    color: #94A3B8;
}
button.pb-primary {
    background-color: #2DD4BF;
    color: #0E1116;
    font-weight: 700;
    border-radius: 8px;
    padding: 8px 14px;
}
button.pb-outline {
    background-color: transparent;
    color: #2DD4BF;
    border: 1px solid #2DD4BF;
    border-radius: 8px;
    padding: 8px 14px;
}
progressbar trough {
    background-color: #0E1116;
    min-height: 8px;
    border-radius: 4px;
}
progressbar progress {
    background-color: #2DD4BF;
    border-radius: 4px;
}
switch:checked {
    background-color: #2DD4BF;
}
entry {
    background-color: #0E1116;
    color: #F1F5F9;
    border: 1px solid rgba(45, 212, 191, 0.35);
    border-radius: 8px;
}
"""


def socket_path() -> str:
    rt = os.environ.get("XDG_RUNTIME_DIR")
    if rt:
        return os.path.join(rt, "phonebridge", "phoned.sock")
    return "/tmp/phonebridge-phoned.sock"


def ipc_call(req: dict) -> dict:
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(10.0)
    sock.connect(socket_path())
    try:
        sock.sendall((json.dumps(req) + "\n").encode())
        buf = bytearray()
        while True:
            chunk = sock.recv(65536)
            if not chunk:
                break
            buf.extend(chunk)
            if b"\n" in chunk:
                break
        line = bytes(buf).splitlines()[0].decode()
        return json.loads(line)
    finally:
        sock.close()


class QrDrawingArea(Gtk.DrawingArea):
    def __init__(self):
        super().__init__()
        self.rows: list[str] = []
        self.set_content_width(220)
        self.set_content_height(220)
        self.set_draw_func(self._draw)

    def set_rows(self, rows: list[str]) -> None:
        self.rows = rows
        self.queue_draw()

    def _draw(self, _area, ctx, width: int, height: int) -> None:
        if not self.rows:
            return
        n = len(self.rows)
        size = min(width, height)
        margin = 12
        cell = max(1.0, (size - 2 * margin) / n)
        ox = (width - cell * n) / 2.0
        oy = (height - cell * n) / 2.0

        # Light quiet zone for reliable phone camera scanning
        ctx.set_source_rgb(0.945, 0.96, 0.976)  # #F1F5F9
        ctx.rectangle(ox - 8, oy - 8, cell * n + 16, cell * n + 16)
        ctx.fill()

        ctx.set_source_rgb(0.055, 0.067, 0.086)  # #0E1116
        for r, row in enumerate(self.rows):
            for c, ch in enumerate(row):
                if ch == "1":
                    ctx.rectangle(ox + c * cell, oy + r * cell, cell + 0.3, cell + 0.3)
        ctx.fill()


class PhoneBridgeWindow(Adw.ApplicationWindow):
    def __init__(self, app: Adw.Application):
        super().__init__(application=app, title="PhoneBridge")
        self.set_default_size(860, 620)
        self.devices: list[dict] = []

        root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        header = Adw.HeaderBar()
        self.stack = Adw.ViewStack()
        switcher = Adw.ViewSwitcher(stack=self.stack, policy=Adw.ViewSwitcherPolicy.WIDE)
        header.set_title_widget(switcher)

        self.status_pill = Gtk.Label(label="...")
        self.status_pill.add_css_class("pb-accent")
        header.pack_end(self.status_pill)
        root.append(header)

        self.feedback_label = Gtk.Label(label="", xalign=0)
        self.feedback_label.add_css_class("pb-accent")
        self.feedback_label.set_margin_start(16)
        self.feedback_label.set_margin_top(6)
        root.append(self.feedback_label)

        self._build_overview_page()
        self._build_media_notifs_page()
        self._build_files_page()
        self._build_devices_page()

        self.stack.set_vexpand(True)
        root.append(self.stack)
        self.set_content(root)

        self._refresh_all()
        GLib.timeout_add_seconds(3, self._periodic_refresh)

    def _run_async(self, fn, on_ok):
        def worker():
            try:
                res = fn()
                GLib.idle_add(on_ok, res, None)
            except Exception as exc:
                GLib.idle_add(on_ok, None, str(exc))

        threading.Thread(target=worker, daemon=True).start()

    def _set_feedback(self, msg: str) -> None:
        self.feedback_label.set_text(msg)

    def _build_overview_page(self) -> None:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        box.set_margin_top(16)
        box.set_margin_bottom(16)
        box.set_margin_start(16)
        box.set_margin_end(16)

        status_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        status_card.add_css_class("pb-card")
        self.host_label = Gtk.Label(label="Daemon: connecting...", xalign=0)
        self.endpoint_label = Gtk.Label(label="", xalign=0, selectable=True)
        self.endpoint_label.add_css_class("pb-muted")
        self.battery_label = Gtk.Label(label="Phone Battery: --", xalign=0)
        status_card.append(self.host_label)
        status_card.append(self.endpoint_label)
        status_card.append(self.battery_label)
        box.append(status_card)

        actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        btn_pair = Gtk.Button(label="Pair New Phone (QR)")
        btn_pair.add_css_class("pb-primary")
        btn_pair.connect("clicked", lambda *_: self._start_pair())

        btn_ping = Gtk.Button(label="Ping Phone")
        btn_ping.add_css_class("pb-outline")
        btn_ping.connect("clicked", lambda *_: self._ping_default())

        btn_ring = Gtk.Button(label="Find My Phone")
        btn_ring.add_css_class("pb-outline")
        btn_ring.connect("clicked", lambda *_: self._find_phone(True))

        btn_stop_ring = Gtk.Button(label="Stop Ring")
        btn_stop_ring.add_css_class("pb-outline")
        btn_stop_ring.connect("clicked", lambda *_: self._find_phone(False))

        for b in (btn_pair, btn_ping, btn_ring, btn_stop_ring):
            actions.append(b)
        box.append(actions)

        self.qr_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.qr_card.add_css_class("pb-card")
        self.qr_card.set_visible(False)
        self.qr_area = QrDrawingArea()
        self.qr_json_label = Gtk.Label(label="", selectable=True, wrap=True)
        self.qr_json_label.add_css_class("pb-muted")
        self.qr_card.append(Gtk.Label(label="Scan with PhoneBridge Android app (valid 2 minutes):", xalign=0))
        self.qr_card.append(self.qr_area)
        self.qr_card.append(self.qr_json_label)
        box.append(self.qr_card)

        self.stack.add_titled(box, "overview", "Overview")

    def _build_media_notifs_page(self) -> None:
        scroll = Gtk.ScrolledWindow()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        box.set_margin_top(16)
        box.set_margin_bottom(16)
        box.set_margin_start(16)
        box.set_margin_end(16)

        media_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        media_card.add_css_class("pb-card")
        title = Gtk.Label(label="Phone Media", xalign=0)
        title.add_css_class("pb-accent")
        self.media_label = Gtk.Label(label="No active phone media", xalign=0, wrap=True)
        media_card.append(title)
        media_card.append(self.media_label)

        m_btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        for cmd, label in (("previous", "Prev"), ("play_pause", "Play / Pause"), ("next", "Next"), ("stop", "Stop")):
            btn = Gtk.Button(label=label)
            btn.add_css_class("pb-primary" if cmd == "play_pause" else "pb-outline")
            btn.connect("clicked", lambda _b, c=cmd: self._send_media(c))
            m_btns.append(btn)
        media_card.append(m_btns)
        box.append(media_card)

        notif_hdr = Gtk.Label(label="Recent Phone Notifications", xalign=0)
        notif_hdr.add_css_class("pb-accent")
        box.append(notif_hdr)
        self.notif_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        box.append(self.notif_box)

        scroll.set_child(box)
        self.stack.add_titled(scroll, "activity", "Notifications & Media")

    def _build_files_page(self) -> None:
        scroll = Gtk.ScrolledWindow()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        box.set_margin_top(16)
        box.set_margin_bottom(16)
        box.set_margin_start(16)
        box.set_margin_end(16)

        top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        btn_send = Gtk.Button(label="Choose File to Send")
        btn_send.add_css_class("pb-primary")
        btn_send.connect("clicked", lambda *_: self._pick_and_send_file())
        hint = Gtk.Label(label="Incoming files save to ~/Downloads/PhoneBridge (BLAKE3 verified)", xalign=0)
        hint.add_css_class("pb-muted")
        top.append(btn_send)
        top.append(hint)
        box.append(top)

        self.transfers_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        box.append(self.transfers_box)

        scroll.set_child(box)
        self.stack.add_titled(scroll, "files", "Files")

    def _build_devices_page(self) -> None:
        scroll = Gtk.ScrolledWindow()
        self.devices_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        self.devices_box.set_margin_top(16)
        self.devices_box.set_margin_bottom(16)
        self.devices_box.set_margin_start(16)
        self.devices_box.set_margin_end(16)
        scroll.set_child(self.devices_box)
        self.stack.add_titled(scroll, "devices", "Devices & Caps")

    def _periodic_refresh(self) -> bool:
        self._refresh_all()
        return True

    def _refresh_all(self) -> None:
        def work():
            st = ipc_call({"cmd": "status"})
            devs = ipc_call({"cmd": "list_devices"})
            tr = ipc_call({"cmd": "list_transfers"})
            notifs = ipc_call({"cmd": "list_notifications"})
            media = ipc_call({"cmd": "media_status", "endpoint_id": None})
            return (st, devs, tr, notifs, media)

        def done(res, err):
            if err or not res:
                self.status_pill.set_text("DAEMON OFFLINE")
                self.host_label.set_text(f"phoned unreachable: {err}")
                return
            st, devs, tr, notifs, media = res
            self.status_pill.set_text(f"{st.get('connected_count', 0)} CONNECTED")
            self.host_label.set_text(f"Host: {st.get('device_name', '')}")
            self.endpoint_label.set_text(f"Endpoint: {st.get('endpoint_id', '')}")
            self.devices = devs.get("devices", [])

            active = [d for d in self.devices if not d.get("revoked")]
            if active and active[0].get("battery"):
                b = active[0]["battery"]
                chg = " (Charging)" if b.get("charging") else ""
                self.battery_label.set_text(f"{active[0]['name']} Battery: {b['level']}%{chg}")
            elif active:
                self.battery_label.set_text(f"{active[0]['name']} Battery: waiting for update")
            else:
                self.battery_label.set_text("No paired device")

            self._render_media(media)
            self._render_notifications(notifs.get("notifications", []))
            self._render_transfers(tr.get("transfers", []))
            self._render_devices(self.devices)

        self._run_async(work, done)

    def _render_media(self, media: dict) -> None:
        pm = media.get("phone")
        if pm:
            state = "Playing" if pm.get("playing") else "Paused"
            self.media_label.set_text(f"{pm.get('title') or 'Untitled'} — {pm.get('artist', '')} [{pm.get('player_name', '')}] ({state})")
        else:
            self.media_label.set_text("No active phone media")

    def _render_notifications(self, items: list[dict]) -> None:
        _clear_box(self.notif_box)
        if not items:
            lbl = Gtk.Label(label="No mirrored notifications yet.", xalign=0)
            lbl.add_css_class("pb-muted")
            self.notif_box.append(lbl)
            return
        for n in items[:15]:
            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            card.add_css_class("pb-card")
            card.append(Gtk.Label(label=f"[{n['app_name']}] {n['title']}", xalign=0, wrap=True))
            body = Gtk.Label(label=n["text"], xalign=0, wrap=True)
            body.add_css_class("pb-muted")
            card.append(body)

            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            if n.get("can_reply"):
                entry = Gtk.Entry(placeholder_text="Inline reply...")
                entry.set_hexpand(True)
                btn_reply = Gtk.Button(label="Send Reply")
                btn_reply.add_css_class("pb-primary")
                btn_reply.connect(
                    "clicked",
                    lambda _b, ep=n["endpoint_id"], nid=n["notif_id"], e=entry: self._reply_notif(ep, nid, e),
                )
                row.append(entry)
                row.append(btn_reply)
            btn_dismiss = Gtk.Button(label="Dismiss")
            btn_dismiss.add_css_class("pb-outline")
            btn_dismiss.connect(
                "clicked",
                lambda _b, ep=n["endpoint_id"], nid=n["notif_id"]: self._dismiss_notif(ep, nid),
            )
            row.append(btn_dismiss)
            card.append(row)
            self.notif_box.append(card)

    def _render_transfers(self, items: list[dict]) -> None:
        _clear_box(self.transfers_box)
        if not items:
            lbl = Gtk.Label(label="No transfers yet.", xalign=0)
            lbl.add_css_class("pb-muted")
            self.transfers_box.append(lbl)
            return
        for t in items:
            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
            card.add_css_class("pb-card")
            card.append(Gtk.Label(label=f"{t['direction'].upper()} • {t['file_name']} ({t['state']})", xalign=0))
            total = max(1, t.get("total_bytes", 1))
            frac = min(1.0, t.get("bytes_done", 0) / total)
            bar = Gtk.ProgressBar(fraction=frac)
            card.append(bar)
            info = Gtk.Label(label=f"{t.get('bytes_done', 0)} / {t.get('total_bytes', 0)} bytes", xalign=0)
            info.add_css_class("pb-muted")
            card.append(info)
            if t.get("error"):
                err = Gtk.Label(label=f"Error: {t['error']}", xalign=0, wrap=True)
                card.append(err)
            self.transfers_box.append(card)

    def _render_devices(self, devices: list[dict]) -> None:
        _clear_box(self.devices_box)
        if not devices:
            lbl = Gtk.Label(label="No paired devices yet.", xalign=0)
            lbl.add_css_class("pb-muted")
            self.devices_box.append(lbl)
            return
        for d in devices:
            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            card.add_css_class("pb-card")
            state = "Revoked" if d["revoked"] else ("Connected (" + (d.get("link_kind") or "") + ")" if d["connected"] else "Offline")
            card.append(Gtk.Label(label=f"{d['name']} — {state}", xalign=0))
            ep = Gtk.Label(label=d["endpoint_id"], xalign=0, selectable=True)
            ep.add_css_class("pb-muted")
            card.append(ep)

            btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            btn_ping = Gtk.Button(label="Ping")
            btn_ping.add_css_class("pb-outline")
            btn_ping.set_sensitive(not d["revoked"])
            btn_ping.connect("clicked", lambda _b, eid=d["endpoint_id"]: self._ping_peer(eid))

            btn_revoke = Gtk.Button(label="Revoke")
            btn_revoke.add_css_class("pb-outline")
            btn_revoke.set_sensitive(not d["revoked"])
            btn_revoke.connect("clicked", lambda _b, eid=d["endpoint_id"]: self._revoke_peer(eid))
            btns.append(btn_ping)
            btns.append(btn_revoke)
            card.append(btns)

            if not d["revoked"]:
                caps = d.get("capabilities", {})
                for key, label in (
                    ("file_transfer", "Allow File Transfer"),
                    ("notifications", "Allow Notifications"),
                    ("media_control", "Allow Media Control"),
                    ("find_phone", "Allow Find My Phone"),
                    ("battery", "Allow Battery Updates"),
                ):
                    row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                    lbl = Gtk.Label(label=label, xalign=0, hexpand=True)
                    sw = Gtk.Switch(active=bool(caps.get(key, False)))
                    sw.connect("state-set", lambda _s, val, eid=d["endpoint_id"], k=key: self._toggle_cap(eid, k, val))
                    row.append(lbl)
                    row.append(sw)
                    card.append(row)
            self.devices_box.append(card)

    def _start_pair(self) -> None:
        self._run_async(
            lambda: ipc_call({"cmd": "pair_start"}),
            lambda res, err: self._on_pair_offer(res, err),
        )

    def _on_pair_offer(self, res, err) -> None:
        if err or not res or res.get("type") == "error":
            self._set_feedback(f"Pair error: {err or res.get('message')}")
            return
        self.qr_area.set_rows(res.get("qr_rows", []))
        self.qr_json_label.set_text(res.get("qr_json", ""))
        self.qr_card.set_visible(True)
        self._set_feedback("QR generated (valid 120s)")

    def _ping_default(self) -> None:
        self._ping_peer(None)

    def _ping_peer(self, eid) -> None:
        self._set_feedback("Pinging...")
        self._run_async(
            lambda: ipc_call({"cmd": "ping", "endpoint_id": eid}),
            lambda res, err: self._set_feedback(
                f"Pong from {res['device_name']}: {res['rtt_ms']}ms ({res['link_kind']})"
                if res and res.get("type") == "pong"
                else f"Ping failed: {err or res.get('message')}"
            ),
        )

    def _find_phone(self, active: bool) -> None:
        self._run_async(
            lambda: ipc_call({"cmd": "find_phone", "endpoint_id": None, "active": active}),
            lambda res, err: self._set_feedback(
                res.get("message", "OK") if res and res.get("type") == "ok" else f"Error: {err or res.get('message')}"
            ),
        )

    def _send_media(self, action: str) -> None:
        self._run_async(
            lambda: ipc_call({"cmd": "media_command", "endpoint_id": None, "action": action}),
            lambda res, err: self._set_feedback(
                res.get("message", "OK") if res and res.get("type") == "ok" else f"Error: {err or res.get('message')}"
            ),
        )

    def _reply_notif(self, ep: str, nid: str, entry: Gtk.Entry) -> None:
        text = entry.get_text().strip()
        if not text:
            return
        entry.set_text("")
        self._run_async(
            lambda: ipc_call({"cmd": "reply_notification", "endpoint_id": ep, "notif_id": nid, "reply_text": text}),
            lambda res, err: self._set_feedback("Reply sent" if res and res.get("type") == "ok" else f"Error: {err or res.get('message')}"),
        )

    def _dismiss_notif(self, ep: str, nid: str) -> None:
        self._run_async(
            lambda: ipc_call({"cmd": "dismiss_notification", "endpoint_id": ep, "notif_id": nid}),
            lambda _r, _e: self._refresh_all(),
        )

    def _revoke_peer(self, eid: str) -> None:
        self._run_async(
            lambda: ipc_call({"cmd": "unpair", "endpoint_id": eid}),
            lambda _r, _e: self._refresh_all(),
        )

    def _toggle_cap(self, eid: str, key: str, val: bool) -> bool:
        self._run_async(
            lambda: ipc_call({"cmd": "set_capability", "endpoint_id": eid, "capability": key, "enabled": val}),
            lambda res, err: self._set_feedback(
                f"{key} -> {'on' if val else 'off'}"
                if res and res.get("type") == "ok"
                else f"Error: {err or res.get('message')}"
            ),
        )
        return False

    def _pick_and_send_file(self) -> None:
        dialog = Gtk.FileDialog(title="Select file to send to phone")
        dialog.open(self, None, self._on_file_chosen)

    def _on_file_chosen(self, dialog: Gtk.FileDialog, result: Gio.AsyncResult) -> None:
        try:
            gfile = dialog.open_finish(result)
        except Exception:
            return
        path = gfile.get_path() if gfile else None
        if not path:
            return
        self._set_feedback(f"Offering {os.path.basename(path)}...")
        self._run_async(
            lambda: ipc_call({"cmd": "send_file", "endpoint_id": None, "path": path}),
            lambda res, err: self._set_feedback(
                res.get("message", "Started")
                if res and res.get("type") == "ok"
                else f"Send failed: {err or res.get('message')}"
            ),
        )


def _clear_box(box: Gtk.Box) -> None:
    child = box.get_first_child()
    while child is not None:
        nxt = child.get_next_sibling()
        box.remove(child)
        child = nxt


class PhoneBridgeApp(Adw.Application):
    def __init__(self):
        super().__init__(application_id="com.phonebridge.desktop")

    def do_activate(self) -> None:
        provider = Gtk.CssProvider()
        provider.load_from_data(CSS.encode())
        Gtk.StyleContext.add_provider_for_display(
            Gdk.Display.get_default(),
            provider,
            Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
        )
        win = self.props.active_window or PhoneBridgeWindow(self)
        win.present()


if __name__ == "__main__":
    app = PhoneBridgeApp()
    sys.exit(app.run(sys.argv))

