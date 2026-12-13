#!/usr/bin/env python3
"""PhoneBridge Desktop GUI (GTK4 / Libadwaita) matching the dark obsidian + teal template."""

from __future__ import annotations

import hashlib
import json
import math
import os
import pathlib
import socket
import subprocess
import sys
import threading
import time
from typing import Any, Callable

import cairo
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk, Pango  # noqa: E402


APP_CSS = """
@define-color window_bg_color #12222C;
@define-color window_fg_color #F7F1E3;
@define-color view_bg_color #12222C;
@define-color view_fg_color #F7F1E3;
@define-color sidebar_bg_color #162933;
@define-color sidebar_fg_color #F7F1E3;
@define-color sidebar_border_color #41697C;
@define-color secondary_sidebar_bg_color #162933;
@define-color secondary_sidebar_fg_color #F7F1E3;
@define-color secondary_sidebar_border_color #41697C;
@define-color headerbar_bg_color #12222C;
@define-color headerbar_fg_color #F7F1E3;
@define-color headerbar_border_color rgba(0, 0, 0, 0);
@define-color headerbar_backdrop_color #12222C;
@define-color headerbar_shade_color rgba(0, 0, 0, 0);
@define-color headerbar_darker_shade_color rgba(0, 0, 0, 0);
@define-color card_bg_color #1B303E;
@define-color card_fg_color #F7F1E3;
@define-color dialog_bg_color #1B303E;
@define-color dialog_fg_color #F7F1E3;
@define-color popover_bg_color #1B303E;
@define-color popover_fg_color #F7F1E3;
@define-color accent_color #EB471F;
@define-color accent_bg_color #EB471F;
@define-color accent_fg_color #140D0A;
@define-color destructive_color #EE9A8F;
@define-color destructive_bg_color #A93838;
@define-color destructive_fg_color #F7F1E3;
@define-color success_color #A9BE8A;
@define-color success_bg_color #42512E;
@define-color success_fg_color #F7F1E3;
@define-color warning_color #D8A431;
@define-color warning_bg_color #D8A431;
@define-color warning_fg_color #140D0A;
@define-color error_color #EE9A8F;
@define-color error_bg_color #A93838;
@define-color error_fg_color #F7F1E3;
@define-color borders #41697C;
@define-color unfocused_borders #41697C;
@define-color theme_bg_color #12222C;
@define-color theme_fg_color #F7F1E3;
@define-color theme_base_color #0E1B23;
@define-color theme_text_color #F7F1E3;
@define-color theme_selected_bg_color #EB471F;
@define-color theme_selected_fg_color #140D0A;
@define-color scrollbar_outline_color transparent;
@define-color shade_color rgba(0, 0, 0, 0.36);

window, .pb-root {
    background-color: #12222C;
    color: #F7F1E3;
    font-family: "Noto Sans", "Noto Sans CJK JP", sans-serif;
}

.pb-sidebar {
    background-color: #162933;
    border-right: 1px solid #41697C;
}

.pb-logo-badge {
    background-color: #EB471F;
    border-radius: 8px;
}

.pb-brand-title {
    font-family: "Noto Serif", "Noto Serif CJK JP", serif;
    font-size: 17px;
    font-weight: 700;
    color: #F7F1E3;
}

button.pb-nav-btn {
    background-image: none;
    background-color: transparent;
    border: 1px solid transparent;
    box-shadow: none;
    border-radius: 8px;
    padding: 9px 12px;
    color: #C0C9B0;
    font-weight: 500;
    font-size: 13.5px;
}

button.pb-nav-btn label, button.pb-nav-btn image {
    color: #C0C9B0;
}

button.pb-nav-btn:hover {
    background-color: #1F3644;
    color: #F7F1E3;
}

button.pb-nav-btn:hover label, button.pb-nav-btn:hover image {
    color: #F7F1E3;
}

button.pb-nav-btn.pb-nav-active {
    background-color: #213A49;
    border-color: #41697C;
    color: #F7F1E3;
    font-weight: 600;
}

button.pb-nav-btn.pb-nav-active label, button.pb-nav-btn.pb-nav-active image {
    color: #F2764A;
}

.pb-sidebar-footer {
    color: #B9C8B4;
    font-size: 12.5px;
}

.pb-page-title {
    font-family: "Noto Serif", "Noto Serif CJK JP", serif;
    font-size: 23px;
    font-weight: 700;
    color: #F7F1E3;
}

.pb-card {
    background-color: #1B303E;
    border: 1px solid #41697C;
    border-radius: 12px;
}

.pb-pad-hero { padding: 20px 20px; }
.pb-pad-metric { padding: 18px 20px; }
.pb-pad-card { padding: 18px 20px; }
.pb-pad-media { padding: 18px 20px; }
.pb-pad-recv { padding: 16px 20px; }
.pb-pad-row { padding: 16px 20px; }
.pb-pad-banner { padding: 14px 20px; }
.pb-pad-drop { padding: 30px 24px; }

.pb-dropzone {
    background-color: #142630;
    border: 1.5px dashed #5A8296;
    border-radius: 12px;
}

.pb-dropzone.pb-drop-hover {
    border-color: #EB471F;
    background-color: rgba(235, 71, 31, 0.10);
}

.pb-micro-label {
    font-size: 11.5px;
    font-weight: 700;
    letter-spacing: 0.75px;
    color: #B9C8B4;
}

.pb-metric-value {
    font-size: 23px;
    font-weight: 700;
    color: #F7F1E3;
}

.pb-endpoint-value {
    font-size: 16px;
    font-weight: 700;
    font-family: monospace;
    color: #F7F1E3;
}

.pb-mono {
    font-family: monospace;
    color: #E7DEC8;
}

.pb-body {
    color: #E7DEC8;
    font-size: 13px;
}

.pb-muted {
    color: #C0C9B0;
    font-size: 13px;
}

.pb-title-md {
    font-family: "Noto Serif", "Noto Serif CJK JP", serif;
    font-size: 18px;
    font-weight: 700;
    color: #F7F1E3;
}

.pb-title-sm {
    font-size: 14px;
    font-weight: 600;
    color: #F7F1E3;
}

button.pb-btn {
    background-image: none;
    box-shadow: none;
    background-color: #2C4C5E;
    border: 1px solid #5A8296;
    border-radius: 8px;
    color: #F7F1E3;
    font-weight: 600;
    font-size: 12.5px;
    padding: 7px 14px;
    min-height: 22px;
}

button.pb-btn label {
    color: #F7F1E3;
}

button.pb-btn:hover {
    background-color: #365B6F;
    border-color: #6E97AB;
}

button.pb-btn:disabled {
    background-color: #1A2B36;
    border-color: #38505F;
    color: #A9BBA6;
}

button.pb-btn:disabled label {
    color: #A9BBA6;
}

button.pb-btn-accent {
    background-image: none;
    box-shadow: none;
    background-color: #EB471F;
    border: 1px solid #EB471F;
    border-radius: 8px;
    color: #140D0A;
    font-weight: 700;
    font-size: 12.5px;
    padding: 7px 15px;
    min-height: 22px;
}

button.pb-btn-accent label {
    color: #140D0A;
    font-weight: 700;
}

button.pb-btn-accent:hover {
    background-color: #F2764A;
    border-color: #F2764A;
}

button.pb-btn-danger {
    background-image: none;
    box-shadow: none;
    background-color: #33191B;
    border: 1px solid rgba(238, 154, 143, 0.55);
    border-radius: 8px;
    color: #EE9A8F;
    font-weight: 600;
    font-size: 12.5px;
    padding: 7px 14px;
    min-height: 22px;
}

button.pb-btn-danger label {
    color: #EE9A8F;
}

button.pb-btn-danger:hover {
    background-color: rgba(235, 71, 31, 0.22);
    border-color: #EE9A8F;
}

button.pb-btn-ghost {
    background-image: none;
    box-shadow: none;
    background-color: transparent;
    border: 1px solid transparent;
    border-radius: 6px;
    color: #C0C9B0;
    padding: 4px 8px;
    font-size: 12.5px;
}

button.pb-btn-ghost:hover {
    background-color: #2C4C5E;
    color: #F7F1E3;
}

dropdown.pb-dropdown > button {
    background-image: none;
    box-shadow: none;
    background-color: #2C4C5E;
    border: 1px solid #5A8296;
    border-radius: 8px;
    color: #F7F1E3;
    font-weight: 600;
    font-size: 13px;
    padding: 7px 14px;
    min-height: 22px;
}

dropdown.pb-dropdown > button:hover {
    background-color: #365B6F;
    border-color: #6E97AB;
}

popover.background contents {
    background-color: #1B303E;
    border: 1px solid #5A8296;
    color: #F7F1E3;
}

.pb-pill-ok {
    background-color: rgba(122, 139, 85, 0.20);
    border: 1px solid rgba(169, 190, 138, 0.50);
    border-radius: 999px;
    color: #A9BE8A;
    font-size: 12.5px;
    font-weight: 600;
    padding: 5px 12px;
}

.pb-pill-off {
    background-color: rgba(65, 105, 124, 0.18);
    border: 1px solid #527E91;
    border-radius: 999px;
    color: #E7DEC8;
    font-size: 12.5px;
    font-weight: 600;
    padding: 5px 12px;
}

.pb-banner-warn {
    background-color: rgba(216, 164, 49, 0.16);
    border: 1px solid rgba(216, 164, 49, 0.55);
    border-radius: 10px;
    color: #D8A431;
}

.pb-row-divider {
    border-top: 1px solid #3A6074;
}

.pb-art-box {
    background-color: #24404F;
    border: 1px solid #41697C;
    border-radius: 10px;
}

.pb-progress trough {
    min-height: 6px;
    border-radius: 999px;
    background-color: #3A6074;
    border: none;
}

.pb-progress progress {
    min-height: 6px;
    border-radius: 999px;
    background-color: #EB471F;
}

entry.pb-entry {
    background-image: none;
    background-color: #0E1B23;
    border: 1px solid #41697C;
    border-radius: 8px;
    color: #F7F1E3;
    padding: 7px 12px;
    min-height: 22px;
}

entry.pb-entry > text {
    color: #F7F1E3;
    caret-color: #EB471F;
}

entry.pb-entry placeholder {
    color: #A9BBA6;
}

entry.pb-entry:focus-within {
    border-color: #EB471F;
}

.pb-msg-out {
    background-color: rgba(235, 71, 31, 0.15);
    border: 1px solid rgba(235, 71, 31, 0.45);
    border-radius: 10px;
    padding: 8px 12px;
}

.pb-msg-in {
    background-color: #2C4C5E;
    border: 1px solid #41697C;
    border-radius: 10px;
    padding: 8px 12px;
}

.pb-toast {
    background-color: #223845;
    border: 1px solid #EB471F;
    border-radius: 10px;
    color: #F7F1E3;
    padding: 9px 15px;
    font-size: 12.5px;
    font-weight: 600;
}

switch.pb-switch {
    background-color: #3A6074;
    border: 1px solid #7FA0B2;
    border-radius: 999px;
    min-width: 46px;
    min-height: 24px;
}

switch.pb-switch:checked {
    background-color: #EB471F;
    border-color: #EB471F;
}

switch.pb-switch slider {
    background-color: #F7F1E3;
    border: 1px solid rgba(20, 13, 10, 0.45);
    border-radius: 999px;
    min-width: 18px;
    min-height: 18px;
    margin: 2px;
}

scrollbar trough {
    background-color: #162933;
    border: none;
    min-width: 14px;
    min-height: 14px;
}

scrollbar slider {
    background-color: #527E91;
    border: none;
    border-radius: 999px;
    min-width: 12px;
    min-height: 12px;
}

scrollbar slider:hover {
    background-color: #6E97AB;
}

entry.pb-entry > text selection {
    background-color: rgba(235, 71, 31, 0.35);
    color: #F7F1E3;
}

button.pb-btn:focus-visible,
button.pb-btn-accent:focus-visible,
button.pb-btn-danger:focus-visible,
button.pb-nav-btn:focus-visible {
    outline: 2px solid #F2764A;
    outline-offset: 2px;
}
"""

AVATAR_PALETTE = [
    (0.17, 0.30, 0.49),  # deep blue
    (0.36, 0.18, 0.43),  # plum
    (0.11, 0.36, 0.23),  # forest green
    (0.42, 0.27, 0.14),  # amber brown
    (0.13, 0.36, 0.42),  # dark teal
]


def default_socket_path() -> pathlib.Path:
    runtime = os.environ.get("XDG_RUNTIME_DIR")
    if runtime:
        return pathlib.Path(runtime) / "phonebridge" / "phoned.sock"
    return pathlib.Path("/tmp") / f"phonebridge-{os.getuid()}" / "phoned.sock"


def downloads_dir() -> pathlib.Path:
    p = pathlib.Path.home() / "Downloads" / "PhoneBridge"
    p.mkdir(parents=True, exist_ok=True)
    return p


def ipc_call(payload: dict[str, Any]) -> dict[str, Any]:
    sock_path = default_socket_path()
    if not sock_path.exists():
        return {"type": "error", "message": "phoned is not running"}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(8.0)
        sock.connect(str(sock_path))
        sock.sendall((json.dumps(payload) + "\n").encode("utf-8"))
        buf = bytearray()
        while True:
            chunk = sock.recv(4096)
            if not chunk:
                break
            buf.extend(chunk)
            if b"\n" in chunk:
                break
    line = bytes(buf).splitlines()[0].decode("utf-8") if buf else "{}"
    return json.loads(line)


def short_id(ep: str) -> str:
    if len(ep) <= 14:
        return ep
    return f"{ep[:6]}...{ep[-6:]}"


def format_age(ts_ms: int | None) -> str:
    if not ts_ms:
        return "just now"
    delta = max(0, int(time.time()) - int(ts_ms // 1000))
    if delta < 45:
        return "just now"
    if delta < 3600:
        return f"{delta // 60}m"
    if delta < 86400:
        return f"{delta // 3600}h"
    return f"{delta // 86400}d"


def format_last_seen(ts_ms: int | None, connected: bool) -> str:
    if connected:
        return "just now"
    if not ts_ms:
        return "never"
    age = format_age(ts_ms)
    return "just now" if age == "just now" else f"{age} ago"


def format_route(link_kind: str | None, connected: bool) -> tuple[str, str]:
    if not connected:
        return ("Offline", "Waiting for peer")
    if link_kind == "IrohDirect":
        return ("Direct", "Peer-to-peer, encrypted")
    if link_kind == "IrohRelay":
        return ("Relay", "Encrypted via relay")
    return (link_kind or "Encrypted", "Peer-to-peer, encrypted")


class BatteryRingWidget(Gtk.DrawingArea):
    def __init__(self) -> None:
        super().__init__()
        self.level: int | None = None
        self.charging: bool = False
        self.set_content_width(92)
        self.set_content_height(92)
        self.set_draw_func(self._draw)

    def update_state(self, level: int | None, charging: bool) -> None:
        self.level = level
        self.charging = charging
        self.queue_draw()

    def _draw(self, _area: Gtk.DrawingArea, ctx: cairo.Context, width: int, height: int) -> None:
        cx, cy = width / 2.0, height / 2.0
        radius = min(width, height) / 2.0 - 7.0

        ctx.set_line_width(7.5)
        ctx.set_line_cap(cairo.LINE_CAP_ROUND)

        # Background track ring
        ctx.set_source_rgb(0.227, 0.376, 0.455)  # #3A6074
        ctx.arc(cx, cy, radius, 0, 2.0 * math.pi)
        ctx.stroke()

        # Progress arc starting from top
        pct = max(0, min(100, self.level)) if self.level is not None else 0
        if self.level is not None and pct > 0:
            start = -math.pi / 2.0
            end = start + (2.0 * math.pi * (pct / 100.0))
            ctx.set_source_rgb(0.922, 0.278, 0.122)  # #EB471F
            ctx.arc(cx, cy, radius, start, end)
            ctx.stroke()

        # Center percentage text
        pct_text = f"{pct}%" if self.level is not None else "—%"
        ctx.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
        ctx.set_font_size(17.5)
        ext = ctx.text_extents(pct_text)
        ctx.set_source_rgb(0.969, 0.945, 0.890)  # #F7F1E3
        ctx.move_to(cx - ext.width / 2.0 - ext.x_bearing, cy - 2.0)
        ctx.show_text(pct_text)

        # Sub-caption ("Charging" / "On battery" / "Unknown")
        sub = (
            "Charging"
            if (self.level is not None and self.charging)
            else ("On battery" if self.level is not None else "Unknown")
        )
        ctx.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_NORMAL)
        ctx.set_font_size(9.8)
        sub_ext = ctx.text_extents(sub)
        ctx.set_source_rgb(0.753, 0.788, 0.690)  # #C0C9B0
        ctx.move_to(cx - sub_ext.width / 2.0 - sub_ext.x_bearing, cy + 13.0)
        ctx.show_text(sub)


class AvatarBadge(Gtk.DrawingArea):
    def __init__(self, app_name: str) -> None:
        super().__init__()
        self.app_name = app_name or "?"
        self.set_content_width(36)
        self.set_content_height(36)
        self.set_valign(Gtk.Align.START)
        self.set_draw_func(self._draw)

    def _draw(self, _area: Gtk.DrawingArea, ctx: cairo.Context, width: int, height: int) -> None:
        digest = hashlib.blake2b(self.app_name.encode("utf-8"), digest_size=1).digest()[0]
        r, g, b = AVATAR_PALETTE[digest % len(AVATAR_PALETTE)]
        cx, cy = width / 2.0, height / 2.0
        ctx.set_source_rgb(r, g, b)
        ctx.arc(cx, cy, min(width, height) / 2.0, 0, 2.0 * math.pi)
        ctx.fill()

        letter = self.app_name.strip()[:1].upper() or "?"
        ctx.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
        ctx.set_font_size(14.0)
        ext = ctx.text_extents(letter)
        ctx.set_source_rgb(0.95, 0.97, 0.99)
        ctx.move_to(
            cx - ext.width / 2.0 - ext.x_bearing,
            cy - ext.height / 2.0 - ext.y_bearing,
        )
        ctx.show_text(letter)


class QrDrawingArea(Gtk.DrawingArea):
    def __init__(self) -> None:
        super().__init__()
        self.rows: list[str] = []
        self.set_content_width(216)
        self.set_content_height(216)
        self.set_halign(Gtk.Align.CENTER)
        self.set_draw_func(self._draw)

    def set_rows(self, rows: list[str]) -> None:
        self.rows = rows
        self.queue_draw()

    def _draw(self, _area: Gtk.DrawingArea, ctx: cairo.Context, width: int, height: int) -> None:
        size = min(width, height)
        ox = (width - size) / 2.0
        oy = (height - size) / 2.0

        # Rounded white card backing
        rad = 12.0
        ctx.new_sub_path()
        ctx.arc(ox + size - rad, oy + rad, rad, -math.pi / 2.0, 0)
        ctx.arc(ox + size - rad, oy + size - rad, rad, 0, math.pi / 2.0)
        ctx.arc(ox + rad, oy + size - rad, rad, math.pi / 2.0, math.pi)
        ctx.arc(ox + rad, oy + rad, rad, math.pi, 3.0 * math.pi / 2.0)
        ctx.close_path()
        ctx.set_source_rgb(1.0, 1.0, 1.0)
        ctx.fill()

        if not self.rows:
            ctx.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_NORMAL)
            ctx.set_font_size(11.5)
            msg = "Generating QR..."
            ext = ctx.text_extents(msg)
            ctx.set_source_rgb(0.25, 0.30, 0.38)
            ctx.move_to(ox + (size - ext.width) / 2.0, oy + size / 2.0 + 4.0)
            ctx.show_text(msg)
            return

        n = len(self.rows)
        quiet = 3
        cell = size / (n + quiet * 2)
        ctx.set_source_rgb(0.05, 0.07, 0.10)
        for r, row in enumerate(self.rows):
            for c, ch in enumerate(row):
                if ch == "1":
                    x = ox + (c + quiet) * cell
                    y = oy + (r + quiet) * cell
                    ctx.rectangle(x, y, cell + 0.35, cell + 0.35)
        ctx.fill()


class PhoneBridgeWindow(Adw.ApplicationWindow):
    def __init__(self, app: Adw.Application) -> None:
        super().__init__(application=app, title="PhoneBridge")
        self.set_default_size(980, 620)
        self.add_css_class("pb-root")

        self.hostname = socket.gethostname() or "linux"
        self.devices: list[dict[str, Any]] = []
        self.selected_ep: str | None = None
        self.qr_rows: list[str] = []
        self._notif_fingerprint: list[tuple[Any, ...]] = []
        self._activity_fingerprint: list[tuple[Any, ...]] = []
        self._transfer_fingerprint: list[tuple[Any, ...]] = []
        self._apps_fingerprint: tuple[Any, ...] | None = None
        self._sessions_fingerprint: list[tuple[Any, ...]] | None = None
        self._v4l2_fingerprint: tuple[Any, ...] | None = None
        self._tel_fingerprint: tuple[Any, ...] | None = None
        self._threads_fingerprint: list[tuple[Any, ...]] | None = None
        self._msgs_fingerprint: tuple[Any, ...] | None = None
        self.synced_apps: list[dict[str, Any]] = []
        self.synced_contacts: list[dict[str, Any]] = []
        self.synced_threads: list[dict[str, Any]] = []
        self.selected_sms_thread_id: int | None = None
        self.selected_sms_address: str = ""
        self.v4l2_sink_values: list[str | None] = [None]
        self._updating_switches = False
        self._toast_timer: int = 0

        overlay = Gtk.Overlay()
        self.set_content(overlay)

        root_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        overlay.set_child(root_box)

        self.toast_label = Gtk.Label()
        self.toast_label.add_css_class("pb-toast")
        self.toast_label.set_halign(Gtk.Align.END)
        self.toast_label.set_valign(Gtk.Align.END)
        self.toast_label.set_margin_end(20)
        self.toast_label.set_margin_bottom(20)
        self.toast_label.set_visible(False)
        overlay.add_overlay(self.toast_label)

        # Left sidebar
        sidebar = self._build_sidebar()
        root_box.append(sidebar)

        # Main stack
        self.stack = Gtk.Stack()
        self.stack.set_hexpand(True)
        self.stack.set_vexpand(True)
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(120)
        root_box.append(self.stack)

        self.stack.add_named(self._build_overview_page(), "overview")
        self.stack.add_named(self._build_activity_page(), "activity")
        self.stack.add_named(self._build_files_page(), "files")
        self.stack.add_named(self._build_apps_page(), "apps")
        self.stack.add_named(self._build_calls_page(), "calls")
        self.stack.add_named(self._build_devices_page(), "devices")

        self._switch_page("overview")
        self.refresh_all()
        GLib.timeout_add(2500, self._on_tick)

    # ------------------------------------------------------------------ Sidebar

    def _build_sidebar(self) -> Gtk.Box:
        sb = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        sb.add_css_class("pb-sidebar")
        sb.set_size_request(214, -1)
        sb.set_margin_top(0)
        sb.set_margin_bottom(0)

        brand = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        brand.set_margin_top(20)
        brand.set_margin_bottom(18)
        brand.set_margin_start(16)
        brand.set_margin_end(16)

        badge = Gtk.Box()
        badge.add_css_class("pb-logo-badge")
        badge.set_size_request(28, 28)
        brand.append(badge)

        title = Gtk.Label(label="PhoneBridge")
        title.add_css_class("pb-brand-title")
        brand.append(title)
        sb.append(brand)

        self.nav_buttons: dict[str, Gtk.Button] = {}
        nav_items = [
            ("overview", "go-home-symbolic", "Overview"),
            ("activity", "alarm-symbolic", "Activity"),
            ("files", "folder-symbolic", "Files"),
            ("apps", "video-display-symbolic", "Apps & Mirror"),
            ("calls", "call-start-symbolic", "Calls & SMS"),
            ("devices", "phone-symbolic", "Devices"),
        ]
        for key, icon_name, label in nav_items:
            btn = Gtk.Button()
            btn.add_css_class("pb-nav-btn")
            btn.set_margin_start(10)
            btn.set_margin_end(10)
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
            row.append(Gtk.Image.new_from_icon_name(icon_name))
            lbl = Gtk.Label(label=label, xalign=0)
            row.append(lbl)
            btn.set_child(row)
            btn.connect("clicked", lambda _b, k=key: self._switch_page(k))
            self.nav_buttons[key] = btn
            sb.append(btn)

        spacer = Gtk.Box()
        spacer.set_vexpand(True)
        sb.append(spacer)

        footer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        footer.set_margin_start(16)
        footer.set_margin_end(16)
        footer.set_margin_bottom(16)

        self.sidebar_host_lbl = Gtk.Label(label=f"This PC · {self.hostname}", xalign=0)
        self.sidebar_host_lbl.add_css_class("pb-sidebar-footer")
        self.sidebar_count_lbl = Gtk.Label(label="0 phones connected", xalign=0)
        self.sidebar_count_lbl.add_css_class("pb-sidebar-footer")
        footer.append(self.sidebar_host_lbl)
        footer.append(self.sidebar_count_lbl)
        sb.append(footer)
        return sb

    def _switch_page(self, name: str) -> None:
        self.stack.set_visible_child_name(name)
        for key, btn in self.nav_buttons.items():
            if key == name:
                btn.add_css_class("pb-nav-active")
            else:
                btn.remove_css_class("pb-nav-active")
        if name == "devices" and not self.qr_rows:
            self._generate_qr()

    # ------------------------------------------------------------ Header helper

    def _make_status_pill(self) -> Gtk.Label:
        pill = Gtk.Label(label="● Offline")
        pill.add_css_class("pb-pill-off")
        pill.set_valign(Gtk.Align.CENTER)
        return pill

    # ------------------------------------------------------------- Overview Page

    def _build_overview_page(self) -> Gtk.ScrolledWindow:
        page, inner = self._page_container()

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        title = Gtk.Label(label="Overview", xalign=0)
        title.add_css_class("pb-page-title")
        title.set_hexpand(True)
        hdr.append(title)

        pair_btn = Gtk.Button(label="+ Pair new phone")
        pair_btn.add_css_class("pb-btn")
        pair_btn.connect("clicked", self._on_open_pairing)
        hdr.append(pair_btn)

        self.ov_status_pill = self._make_status_pill()
        hdr.append(self.ov_status_pill)
        inner.append(hdr)

        # Hero card
        hero = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=20)
        hero.add_css_class("pb-card")
        hero.add_css_class("pb-pad-hero")

        self.battery_ring = BatteryRingWidget()
        hero.append(self.battery_ring)

        hero_right = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        hero_right.set_hexpand(True)
        hero_right.set_valign(Gtk.Align.CENTER)

        self.ov_dev_name = Gtk.Label(label="No paired phone", xalign=0)
        self.ov_dev_name.add_css_class("pb-title-md")
        hero_right.append(self.ov_dev_name)

        self.ov_dev_sub = Gtk.Label(label="Click '+ Pair new phone' to connect", xalign=0)
        self.ov_dev_sub.add_css_class("pb-muted")
        hero_right.append(self.ov_dev_sub)

        btn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        btn_row.set_margin_top(6)

        ping_btn = Gtk.Button(label="Ping")
        ping_btn.add_css_class("pb-btn")
        ping_btn.connect("clicked", lambda _b: self._do_ping())

        find_btn = Gtk.Button(label="Find my phone")
        find_btn.add_css_class("pb-btn-accent")
        find_btn.connect("clicked", lambda _b: self._do_find(True))

        stop_btn = Gtk.Button(label="Stop ring")
        stop_btn.add_css_class("pb-btn")
        stop_btn.connect("clicked", lambda _b: self._do_find(False))

        btn_row.append(ping_btn)
        btn_row.append(find_btn)
        btn_row.append(stop_btn)
        hero_right.append(btn_row)
        hero.append(hero_right)
        inner.append(hero)

        # 3-card metrics row (equal height across all 3 cards)
        metrics_grid = Gtk.Grid(column_homogeneous=True, row_homogeneous=True, column_spacing=14)

        # Latency card
        lat_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        lat_card.add_css_class("pb-card")
        lat_card.add_css_class("pb-pad-metric")
        lat_card.set_valign(Gtk.Align.FILL)
        l_lbl = Gtk.Label(label="LATENCY", xalign=0)
        l_lbl.add_css_class("pb-micro-label")
        self.ov_latency_val = Gtk.Label(label="— ms", xalign=0)
        self.ov_latency_val.add_css_class("pb-metric-value")
        l_sub = Gtk.Label(label="Round trip", xalign=0)
        l_sub.add_css_class("pb-muted")
        lat_card.append(l_lbl)
        lat_card.append(self.ov_latency_val)
        lat_card.append(l_sub)
        metrics_grid.attach(lat_card, 0, 0, 1, 1)

        # Route card
        rte_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        rte_card.add_css_class("pb-card")
        rte_card.add_css_class("pb-pad-metric")
        rte_card.set_valign(Gtk.Align.FILL)
        r_lbl = Gtk.Label(label="ROUTE", xalign=0)
        r_lbl.add_css_class("pb-micro-label")
        self.ov_route_val = Gtk.Label(label="Offline", xalign=0)
        self.ov_route_val.add_css_class("pb-metric-value")
        self.ov_route_sub = Gtk.Label(label="Waiting for peer", xalign=0)
        self.ov_route_sub.add_css_class("pb-muted")
        rte_card.append(r_lbl)
        rte_card.append(self.ov_route_val)
        rte_card.append(self.ov_route_sub)
        metrics_grid.attach(rte_card, 1, 0, 1, 1)

        # Endpoint ID card
        ep_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        ep_card.add_css_class("pb-card")
        ep_card.add_css_class("pb-pad-metric")
        ep_card.set_valign(Gtk.Align.FILL)
        e_lbl = Gtk.Label(label="ENDPOINT ID", xalign=0)
        e_lbl.add_css_class("pb-micro-label")
        self.ov_ep_val = Gtk.Label(label="—", xalign=0)
        self.ov_ep_val.add_css_class("pb-endpoint-value")
        self.copy_ep_btn = Gtk.Button(label="Copy full ID")
        self.copy_ep_btn.add_css_class("pb-btn")
        self.copy_ep_btn.set_halign(Gtk.Align.START)
        self.copy_ep_btn.connect("clicked", self._on_copy_endpoint_id)
        ep_card.append(e_lbl)
        ep_card.append(self.ov_ep_val)
        ep_card.append(self.copy_ep_btn)
        metrics_grid.attach(ep_card, 2, 0, 1, 1)

        inner.append(metrics_grid)

        # Bluetooth Audio Routing card (Phone vs Laptop toggles)
        audio_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        audio_card.add_css_class("pb-card")

        audio_top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        audio_top.add_css_class("pb-pad-row")
        audio_hdr = Gtk.Label(label="AUDIO ROUTING", xalign=0)
        audio_hdr.add_css_class("pb-micro-label")
        audio_hdr.set_hexpand(True)
        audio_top.append(audio_hdr)

        self.ov_bt_audio_lbl = Gtk.Label(label="Bluetooth: checking...", xalign=1)
        self.ov_bt_audio_lbl.add_css_class("pb-muted")
        audio_top.append(self.ov_bt_audio_lbl)
        audio_card.append(audio_top)

        media_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        media_row.add_css_class("pb-pad-row")
        media_row.add_css_class("pb-row-divider")
        media_left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        media_left.set_hexpand(True)
        media_title = Gtk.Label(label="Phone media audio", xalign=0)
        media_title.add_css_class("pb-title-sm")
        media_sub = Gtk.Label(label="Music, videos & app sound over Bluetooth", xalign=0)
        media_sub.add_css_class("pb-muted")
        media_left.append(media_title)
        media_left.append(media_sub)
        media_row.append(media_left)

        media_btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        media_btns.set_valign(Gtk.Align.CENTER)
        self.ov_media_phone_btn = Gtk.Button(label="Phone")
        self.ov_media_phone_btn.set_size_request(88, -1)
        self.ov_media_phone_btn.add_css_class("pb-btn-accent")
        self.ov_media_phone_btn.connect("clicked", lambda _b: self._on_set_media_audio_target("phone"))
        self.ov_media_laptop_btn = Gtk.Button(label="Laptop")
        self.ov_media_laptop_btn.set_size_request(88, -1)
        self.ov_media_laptop_btn.add_css_class("pb-btn")
        self.ov_media_laptop_btn.connect("clicked", lambda _b: self._on_set_media_audio_target("laptop"))
        media_btns.append(self.ov_media_phone_btn)
        media_btns.append(self.ov_media_laptop_btn)
        media_row.append(media_btns)
        audio_card.append(media_row)

        call_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        call_row.add_css_class("pb-pad-row")
        call_row.add_css_class("pb-row-divider")
        call_left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        call_left.set_hexpand(True)
        call_title = Gtk.Label(label="Call audio", xalign=0)
        call_title.add_css_class("pb-title-sm")
        call_sub = Gtk.Label(label="Phone calls via Bluetooth HFP", xalign=0)
        call_sub.add_css_class("pb-muted")
        call_left.append(call_title)
        call_left.append(call_sub)
        call_row.append(call_left)

        call_btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        call_btns.set_valign(Gtk.Align.CENTER)
        self.ov_call_phone_btn = Gtk.Button(label="Phone")
        self.ov_call_phone_btn.set_size_request(88, -1)
        self.ov_call_phone_btn.add_css_class("pb-btn-accent")
        self.ov_call_phone_btn.connect("clicked", lambda _b: self._on_set_audio_target("phone"))
        self.ov_call_laptop_btn = Gtk.Button(label="Laptop")
        self.ov_call_laptop_btn.set_size_request(88, -1)
        self.ov_call_laptop_btn.add_css_class("pb-btn")
        self.ov_call_laptop_btn.connect("clicked", lambda _b: self._on_set_audio_target("laptop"))
        call_btns.append(self.ov_call_phone_btn)
        call_btns.append(self.ov_call_laptop_btn)
        call_row.append(call_btns)
        audio_card.append(call_row)
        inner.append(audio_card)

        # Recent activity card
        act_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        act_card.add_css_class("pb-card")
        act_card.add_css_class("pb-pad-card")
        act_card.set_vexpand(True)

        act_hdr = Gtk.Label(label="RECENT ACTIVITY", xalign=0)
        act_hdr.add_css_class("pb-micro-label")
        act_card.append(act_hdr)

        self.activity_list_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        act_card.append(self.activity_list_box)
        inner.append(act_card)

        return page

    # ------------------------------------------------------------- Activity Page

    def _build_activity_page(self) -> Gtk.ScrolledWindow:
        page, inner = self._page_container()

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        title = Gtk.Label(label="Activity", xalign=0)
        title.add_css_class("pb-page-title")
        title.set_hexpand(True)
        hdr.append(title)
        self.act_status_pill = self._make_status_pill()
        hdr.append(self.act_status_pill)
        inner.append(hdr)

        # Phone Media card
        media_card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=16)
        media_card.add_css_class("pb-card")
        media_card.add_css_class("pb-pad-media")

        art_box = Gtk.Box()
        art_box.add_css_class("pb-art-box")
        art_box.set_size_request(64, 64)
        art_icon = Gtk.Image.new_from_icon_name("audio-x-generic-symbolic")
        art_icon.set_pixel_size(24)
        art_icon.set_halign(Gtk.Align.CENTER)
        art_icon.set_valign(Gtk.Align.CENTER)
        art_icon.set_hexpand(True)
        art_box.append(art_icon)
        media_card.append(art_box)

        media_mid = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        media_mid.set_hexpand(True)
        media_mid.set_valign(Gtk.Align.CENTER)

        m_lbl = Gtk.Label(label="PHONE MEDIA", xalign=0)
        m_lbl.add_css_class("pb-micro-label")
        self.media_title_lbl = Gtk.Label(label="Nothing playing on phone", xalign=0)
        self.media_title_lbl.add_css_class("pb-title-sm")
        self.media_artist_lbl = Gtk.Label(label="Start media playback on your phone", xalign=0)
        self.media_artist_lbl.add_css_class("pb-muted")
        self.media_progress = Gtk.ProgressBar()
        self.media_progress.add_css_class("pb-progress")
        self.media_progress.set_margin_top(6)

        media_mid.append(m_lbl)
        media_mid.append(self.media_title_lbl)
        media_mid.append(self.media_artist_lbl)
        media_mid.append(self.media_progress)
        media_card.append(media_mid)

        media_btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        media_btns.set_valign(Gtk.Align.CENTER)

        prev_btn = Gtk.Button(label="Prev")
        prev_btn.add_css_class("pb-btn")
        prev_btn.connect("clicked", lambda _b: self._do_media("previous"))

        self.media_play_btn = Gtk.Button(label="Pause")
        self.media_play_btn.add_css_class("pb-btn-accent")
        self.media_play_btn.connect("clicked", lambda _b: self._do_media("play_pause"))

        next_btn = Gtk.Button(label="Next")
        next_btn.add_css_class("pb-btn")
        next_btn.connect("clicked", lambda _b: self._do_media("next"))

        stop_btn = Gtk.Button(label="Stop")
        stop_btn.add_css_class("pb-btn")
        stop_btn.connect("clicked", lambda _b: self._do_media("stop"))

        for b in (prev_btn, self.media_play_btn, next_btn, stop_btn):
            media_btns.append(b)
        media_card.append(media_btns)
        inner.append(media_card)

        # Phone notifications section header + Clear all
        notif_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        notif_hdr.set_margin_top(6)
        n_lbl = Gtk.Label(label="PHONE NOTIFICATIONS", xalign=0)
        n_lbl.add_css_class("pb-micro-label")
        n_lbl.set_hexpand(True)
        notif_hdr.append(n_lbl)

        clear_btn = Gtk.Button(label="Clear all")
        clear_btn.add_css_class("pb-btn")
        clear_btn.connect("clicked", self._on_clear_notifications)
        notif_hdr.append(clear_btn)
        inner.append(notif_hdr)

        # Grouped notifications card
        self.notif_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.notif_card.add_css_class("pb-card")
        self.notif_card.set_vexpand(True)
        inner.append(self.notif_card)

        return page

    # --------------------------------------------------------------- Files Page

    def _build_files_page(self) -> Gtk.ScrolledWindow:
        page, inner = self._page_container()

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        title = Gtk.Label(label="Files", xalign=0)
        title.add_css_class("pb-page-title")
        title.set_hexpand(True)
        hdr.append(title)
        self.files_status_pill = self._make_status_pill()
        hdr.append(self.files_status_pill)
        inner.append(hdr)

        # Conditional amber warning banner when file_transfer is off
        self.files_warn_banner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        self.files_warn_banner.add_css_class("pb-banner-warn")
        self.files_warn_banner.add_css_class("pb-pad-banner")
        warn_lbl = Gtk.Label(label="File transfer is off for this phone.", xalign=0)
        warn_lbl.set_hexpand(True)
        enable_btn = Gtk.Button(label="Enable")
        enable_btn.add_css_class("pb-btn")
        enable_btn.connect("clicked", self._on_enable_file_transfer)
        self.files_warn_banner.append(warn_lbl)
        self.files_warn_banner.append(enable_btn)
        self.files_warn_banner.set_visible(False)
        inner.append(self.files_warn_banner)

        # Drag-and-drop dropzone
        self.dropzone = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.dropzone.add_css_class("pb-dropzone")
        self.dropzone.add_css_class("pb-pad-drop")

        self.drop_title_lbl = Gtk.Label(label="Drop files to send to phone", xalign=0.5)
        self.drop_title_lbl.add_css_class("pb-title-sm")
        drop_sub = Gtk.Label(label="or pick them from your computer", xalign=0.5)
        drop_sub.add_css_class("pb-muted")
        choose_btn = Gtk.Button(label="Choose files")
        choose_btn.add_css_class("pb-btn-accent")
        choose_btn.set_halign(Gtk.Align.CENTER)
        choose_btn.set_margin_top(8)
        choose_btn.connect("clicked", self._on_choose_files)

        self.dropzone.append(self.drop_title_lbl)
        self.dropzone.append(drop_sub)
        self.dropzone.append(choose_btn)

        drop_target = Gtk.DropTarget.new(Gdk.FileList, Gdk.DragAction.COPY)
        drop_target.connect("enter", self._on_drag_enter)
        drop_target.connect("leave", self._on_drag_leave)
        drop_target.connect("drop", self._on_drop_files)
        self.dropzone.add_controller(drop_target)
        inner.append(self.dropzone)

        # RECEIVED FILES GO TO card
        recv_card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        recv_card.add_css_class("pb-card")
        recv_card.add_css_class("pb-pad-recv")

        recv_left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        recv_left.set_hexpand(True)
        r_hdr = Gtk.Label(label="RECEIVED FILES GO TO", xalign=0)
        r_hdr.add_css_class("pb-micro-label")
        dl = downloads_dir()
        display_dl = str(dl).replace(str(pathlib.Path.home()), "~", 1)
        r_path = Gtk.Label(label=display_dl, xalign=0)
        r_path.add_css_class("pb-mono")
        recv_left.append(r_hdr)
        recv_left.append(r_path)
        recv_card.append(recv_left)

        blake_pill = Gtk.Label(label="BLAKE3 verified")
        blake_pill.add_css_class("pb-pill-ok")
        blake_pill.set_valign(Gtk.Align.CENTER)
        recv_card.append(blake_pill)

        open_btn = Gtk.Button(label="Open folder")
        open_btn.add_css_class("pb-btn")
        open_btn.set_valign(Gtk.Align.CENTER)
        open_btn.connect("clicked", self._on_open_folder)
        recv_card.append(open_btn)
        inner.append(recv_card)

        # TRANSFERS section
        tx_hdr = Gtk.Label(label="TRANSFERS", xalign=0)
        tx_hdr.add_css_class("pb-micro-label")
        tx_hdr.set_margin_top(6)
        inner.append(tx_hdr)

        self.transfers_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        self.transfers_card.add_css_class("pb-card")
        self.transfers_card.add_css_class("pb-pad-card")
        self.transfers_card.set_vexpand(True)
        inner.append(self.transfers_card)

        return page

    # -------------------------------------------------------- Apps & Mirror Page

    def _build_apps_page(self) -> Gtk.ScrolledWindow:
        page, inner = self._page_container()

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        title = Gtk.Label(label="Apps & Mirror", xalign=0)
        title.add_css_class("pb-page-title")
        title.set_hexpand(True)
        hdr.append(title)

        self.apps_status_pill = self._make_status_pill()
        hdr.append(self.apps_status_pill)

        sync_btn = Gtk.Button(label="Sync apps")
        sync_btn.add_css_class("pb-btn")
        sync_btn.connect("clicked", self._on_sync_apps_clicked)
        hdr.append(sync_btn)

        mirror_btn = Gtk.Button(label="Mirror screen")
        mirror_btn.add_css_class("pb-btn-accent")
        mirror_btn.connect("clicked", self._on_start_mirror_clicked)
        hdr.append(mirror_btn)
        inner.append(hdr)

        self.apps_warn_banner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        self.apps_warn_banner.add_css_class("pb-banner-warn")
        self.apps_warn_banner.add_css_class("pb-pad-banner")
        warn_lbl = Gtk.Label(label="Screen mirror & apps is off for this phone.", xalign=0)
        warn_lbl.set_hexpand(True)
        enable_btn = Gtk.Button(label="Enable")
        enable_btn.add_css_class("pb-btn")
        enable_btn.connect("clicked", self._on_enable_screen_mirror)
        self.apps_warn_banner.append(warn_lbl)
        self.apps_warn_banner.append(enable_btn)
        self.apps_warn_banner.set_visible(False)
        inner.append(self.apps_warn_banner)

        # Webcam & Active scrcpy Sessions card
        cam_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        cam_card.add_css_class("pb-card")
        cam_card.add_css_class("pb-pad-card")

        cam_hdr = Gtk.Label(label="WEBCAM & ACTIVE SESSIONS", xalign=0)
        cam_hdr.add_css_class("pb-micro-label")
        cam_card.append(cam_hdr)

        cam_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.cam_facing_dd = Gtk.DropDown.new_from_strings(["Back camera", "Front camera"])
        self.cam_facing_dd.add_css_class("pb-dropdown")
        self.cam_facing_dd.set_valign(Gtk.Align.CENTER)
        cam_row.append(self.cam_facing_dd)

        self.cam_sink_dd = Gtk.DropDown.new_from_strings(["Preview window"])
        self.cam_sink_dd.add_css_class("pb-dropdown")
        self.cam_sink_dd.set_valign(Gtk.Align.CENTER)
        self.cam_sink_dd.set_hexpand(True)
        cam_row.append(self.cam_sink_dd)

        start_cam_btn = Gtk.Button(label="Start webcam")
        start_cam_btn.add_css_class("pb-btn")
        start_cam_btn.connect("clicked", self._on_start_webcam_clicked)
        cam_row.append(start_cam_btn)

        stop_all_btn = Gtk.Button(label="Stop all")
        stop_all_btn.add_css_class("pb-btn")
        stop_all_btn.connect("clicked", lambda _b: self._stop_scrcpy(None))
        cam_row.append(stop_all_btn)
        cam_card.append(cam_row)

        self.webcam_help_lbl = Gtk.Label(label="Checking V4L2 camera sinks...", xalign=0)
        self.webcam_help_lbl.add_css_class("pb-muted")
        self.webcam_help_lbl.set_wrap(True)
        cam_card.append(self.webcam_help_lbl)

        self.sessions_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        cam_card.append(self.sessions_box)
        inner.append(cam_card)

        # Android Apps card
        apps_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        apps_hdr.set_margin_top(6)
        self.apps_count_lbl = Gtk.Label(label="ANDROID APPS (0)", xalign=0)
        self.apps_count_lbl.add_css_class("pb-micro-label")
        self.apps_count_lbl.set_hexpand(True)
        apps_hdr.append(self.apps_count_lbl)

        self.app_search_entry = Gtk.Entry(placeholder_text="Filter apps (also in Noctalia launcher)...")
        self.app_search_entry.add_css_class("pb-entry")
        self.app_search_entry.set_size_request(260, -1)
        self.app_search_entry.connect("changed", lambda _e: self._render_apps_list())
        apps_hdr.append(self.app_search_entry)
        inner.append(apps_hdr)

        self.apps_list_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.apps_list_card.add_css_class("pb-card")
        self.apps_list_card.set_vexpand(True)
        inner.append(self.apps_list_card)

        return page

    # -------------------------------------------------------- Calls & SMS Page

    def _build_calls_page(self) -> Gtk.ScrolledWindow:
        page, inner = self._page_container()

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        title = Gtk.Label(label="Calls & SMS", xalign=0)
        title.add_css_class("pb-page-title")
        title.set_hexpand(True)
        hdr.append(title)

        self.calls_status_pill = self._make_status_pill()
        hdr.append(self.calls_status_pill)

        ref_btn = Gtk.Button(label="Refresh")
        ref_btn.add_css_class("pb-btn")
        ref_btn.connect("clicked", self._on_refresh_calls_sms)
        hdr.append(ref_btn)
        inner.append(hdr)

        self.calls_warn_banner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        self.calls_warn_banner.add_css_class("pb-banner-warn")
        self.calls_warn_banner.add_css_class("pb-pad-banner")
        c_warn_lbl = Gtk.Label(label="Calls or SMS capability is off for this phone.", xalign=0)
        c_warn_lbl.set_hexpand(True)
        c_enable_btn = Gtk.Button(label="Enable Calls & SMS")
        c_enable_btn.add_css_class("pb-btn")
        c_enable_btn.connect("clicked", self._on_enable_calls_sms)
        self.calls_warn_banner.append(c_warn_lbl)
        self.calls_warn_banner.append(c_enable_btn)
        self.calls_warn_banner.set_visible(False)
        inner.append(self.calls_warn_banner)

        # Telephony / Dialer card
        tel_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        tel_card.add_css_class("pb-card")
        tel_card.add_css_class("pb-pad-card")

        tel_top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        tel_hdr = Gtk.Label(label="TELEPHONY & CALL AUDIO", xalign=0)
        tel_hdr.add_css_class("pb-micro-label")
        tel_hdr.set_hexpand(True)
        tel_top.append(tel_hdr)

        self.audio_phone_btn = Gtk.Button(label="Audio: Phone")
        self.audio_phone_btn.set_size_request(118, -1)
        self.audio_phone_btn.add_css_class("pb-btn-accent")
        self.audio_phone_btn.connect("clicked", lambda _b: self._on_set_audio_target("phone"))
        tel_top.append(self.audio_phone_btn)

        self.audio_laptop_btn = Gtk.Button(label="Audio: Laptop")
        self.audio_laptop_btn.set_size_request(118, -1)
        self.audio_laptop_btn.add_css_class("pb-btn")
        self.audio_laptop_btn.connect("clicked", lambda _b: self._on_set_audio_target("laptop"))
        tel_top.append(self.audio_laptop_btn)
        tel_card.append(tel_top)

        self.tel_status_lbl = Gtk.Label(label="Checking PipeWire HFP gateway...", xalign=0)
        self.tel_status_lbl.add_css_class("pb-muted")
        self.tel_status_lbl.set_wrap(True)
        tel_card.append(self.tel_status_lbl)

        self.active_call_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.active_call_box.add_css_class("pb-row-divider")
        self.active_call_box.set_margin_top(6)
        self.active_call_box.set_visible(False)
        self.active_call_lbl = Gtk.Label(label="", xalign=0)
        self.active_call_lbl.add_css_class("pb-title-sm")
        self.active_call_lbl.set_hexpand(True)
        self.active_call_box.append(self.active_call_lbl)

        self.answer_call_btn = Gtk.Button(label="Answer")
        self.answer_call_btn.add_css_class("pb-btn-accent")
        self.answer_call_btn.connect("clicked", self._on_answer_call)
        self.active_call_box.append(self.answer_call_btn)

        self.hangup_call_btn = Gtk.Button(label="Hangup")
        self.hangup_call_btn.add_css_class("pb-btn-danger")
        self.hangup_call_btn.connect("clicked", self._on_hangup_call)
        self.active_call_box.append(self.hangup_call_btn)

        self.dtmf_entry = Gtk.Entry(placeholder_text="DTMF")
        self.dtmf_entry.add_css_class("pb-entry")
        self.dtmf_entry.set_size_request(90, -1)
        self.dtmf_entry.connect("activate", self._on_send_dtmf)
        self.active_call_box.append(self.dtmf_entry)

        dtmf_btn = Gtk.Button(label="Tones")
        dtmf_btn.add_css_class("pb-btn")
        dtmf_btn.connect("clicked", self._on_send_dtmf)
        self.active_call_box.append(dtmf_btn)
        tel_card.append(self.active_call_box)

        dial_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.dial_entry = Gtk.Entry(placeholder_text="Enter number or search contact name...")
        self.dial_entry.add_css_class("pb-entry")
        self.dial_entry.set_hexpand(True)
        self.dial_entry.connect("changed", lambda _e: self._render_contact_suggestions())
        self.dial_entry.connect("activate", self._on_dial_clicked)
        dial_row.append(self.dial_entry)

        dial_btn = Gtk.Button(label="Call")
        dial_btn.add_css_class("pb-btn-accent")
        dial_btn.connect("clicked", self._on_dial_clicked)
        dial_row.append(dial_btn)
        tel_card.append(dial_row)

        self.contact_suggestions_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        tel_card.append(self.contact_suggestions_box)
        inner.append(tel_card)

        # SMS Threads + Messages card
        sms_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        sms_hdr.set_margin_top(4)
        s_lbl = Gtk.Label(label="SMS CONVERSATIONS", xalign=0)
        s_lbl.add_css_class("pb-micro-label")
        s_lbl.set_hexpand(True)
        sms_hdr.append(s_lbl)

        rcs_note = Gtk.Label(label="Standard SMS synced · RCS via notification reply")
        rcs_note.add_css_class("pb-muted")
        sms_hdr.append(rcs_note)

        new_sms_btn = Gtk.Button(label="New SMS")
        new_sms_btn.add_css_class("pb-btn")
        new_sms_btn.connect("clicked", self._on_new_sms_clicked)
        sms_hdr.append(new_sms_btn)
        inner.append(sms_hdr)

        sms_split = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        sms_split.set_vexpand(True)

        threads_scroll = Gtk.ScrolledWindow()
        threads_scroll.set_overlay_scrolling(False)
        threads_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        threads_scroll.set_size_request(264, 290)
        threads_scroll.add_css_class("pb-card")
        self.sms_threads_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        self.sms_threads_box.set_margin_top(8)
        self.sms_threads_box.set_margin_bottom(8)
        self.sms_threads_box.set_margin_start(8)
        self.sms_threads_box.set_margin_end(8)
        threads_scroll.set_child(self.sms_threads_box)
        sms_split.append(threads_scroll)

        conv_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        conv_card.add_css_class("pb-card")
        conv_card.add_css_class("pb-pad-card")
        conv_card.set_hexpand(True)

        self.sms_recipient_entry = Gtk.Entry(placeholder_text="Select a thread or enter recipient number...")
        self.sms_recipient_entry.add_css_class("pb-entry")
        conv_card.append(self.sms_recipient_entry)

        msgs_scroll = Gtk.ScrolledWindow()
        msgs_scroll.set_overlay_scrolling(False)
        msgs_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        msgs_scroll.set_vexpand(True)
        msgs_scroll.set_min_content_height(210)
        self.sms_messages_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.sms_messages_box.set_margin_top(4)
        self.sms_messages_box.set_margin_bottom(4)
        self.sms_messages_box.set_margin_end(6)
        msgs_scroll.set_child(self.sms_messages_box)
        conv_card.append(msgs_scroll)

        send_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.sms_compose_entry = Gtk.Entry(placeholder_text="Write SMS message...")
        self.sms_compose_entry.add_css_class("pb-entry")
        self.sms_compose_entry.set_hexpand(True)
        self.sms_compose_entry.connect("activate", self._on_send_sms_clicked)
        send_row.append(self.sms_compose_entry)

        send_sms_btn = Gtk.Button(label="Send SMS")
        send_sms_btn.add_css_class("pb-btn-accent")
        send_sms_btn.connect("clicked", self._on_send_sms_clicked)
        send_row.append(send_sms_btn)
        conv_card.append(send_row)

        sms_split.append(conv_card)
        inner.append(sms_split)

        return page

    # ------------------------------------------------------------- Devices Page

    def _build_devices_page(self) -> Gtk.ScrolledWindow:
        page, inner = self._page_container()

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        title = Gtk.Label(label="Devices", xalign=0)
        title.add_css_class("pb-page-title")
        title.set_hexpand(True)
        hdr.append(title)

        pair_btn = Gtk.Button(label="+ Pair new phone")
        pair_btn.add_css_class("pb-btn-accent")
        pair_btn.connect("clicked", lambda _b: self._generate_qr())
        hdr.append(pair_btn)
        inner.append(hdr)

        cols = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=16)
        cols.set_vexpand(True)

        # Left column (~60%)
        left_col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        left_col.set_hexpand(True)

        # Device header card
        dev_card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        dev_card.add_css_class("pb-card")
        dev_card.add_css_class("pb-pad-recv")

        dev_info = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        dev_info.set_hexpand(True)
        self.dev_card_name = Gtk.Label(label="No paired phone", xalign=0)
        self.dev_card_name.add_css_class("pb-title-md")
        self.dev_card_ep = Gtk.Label(label="—", xalign=0)
        self.dev_card_ep.add_css_class("pb-muted")
        dev_info.append(self.dev_card_name)
        dev_info.append(self.dev_card_ep)
        dev_card.append(dev_info)

        d_ping = Gtk.Button(label="Ping")
        d_ping.add_css_class("pb-btn")
        d_ping.set_valign(Gtk.Align.CENTER)
        d_ping.connect("clicked", lambda _b: self._do_ping())

        d_revoke = Gtk.Button(label="Revoke")
        d_revoke.add_css_class("pb-btn-danger")
        d_revoke.set_valign(Gtk.Align.CENTER)
        d_revoke.connect("clicked", self._on_revoke_clicked)

        dev_card.append(d_ping)
        dev_card.append(d_revoke)
        left_col.append(dev_card)

        # Mount & sync card
        mount_card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        mount_card.add_css_class("pb-card")
        mount_card.add_css_class("pb-pad-recv")
        mount_left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        mount_left.set_hexpand(True)
        m_hdr = Gtk.Label(label="PHONE FOLDER MOUNT & SYNC", xalign=0)
        m_hdr.add_css_class("pb-micro-label")
        self.sync_status_lbl = Gtk.Label(label="Not mounted", xalign=0)
        self.sync_status_lbl.add_css_class("pb-muted")
        mount_left.append(m_hdr)
        mount_left.append(self.sync_status_lbl)
        mount_card.append(mount_left)
        mount_btn = Gtk.Button(label="Mount")
        mount_btn.add_css_class("pb-btn-accent")
        mount_btn.set_valign(Gtk.Align.CENTER)
        mount_btn.connect("clicked", lambda _b: self._run_ipc({"cmd": "mount_phone"}, lambda r: self._show_toast(r.get("message", "Mount failed")) or self.refresh_all()))
        unmount_btn = Gtk.Button(label="Unmount")
        unmount_btn.add_css_class("pb-btn")
        unmount_btn.set_valign(Gtk.Align.CENTER)
        unmount_btn.connect("clicked", lambda _b: self._run_ipc({"cmd": "unmount_phone"}, lambda r: self._show_toast(r.get("message", "Unmount failed")) or self.refresh_all()))
        syncnow_btn = Gtk.Button(label="Sync now")
        syncnow_btn.add_css_class("pb-btn")
        syncnow_btn.set_valign(Gtk.Align.CENTER)
        syncnow_btn.connect("clicked", lambda _b: self._run_ipc({"cmd": "sync_now"}, lambda r: self._show_toast(r.get("message", "Sync triggered")) or self.refresh_all()))
        mount_card.append(mount_btn)
        mount_card.append(unmount_btn)
        mount_card.append(syncnow_btn)
        left_col.append(mount_card)

        # Capabilities card
        caps_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        caps_card.add_css_class("pb-card")

        cap_specs = [
            ("file_transfer", "File transfer", "Send and receive files"),
            ("notifications", "Notifications", "Mirror phone alerts here"),
            ("media_control", "Media control", "Play, pause and skip"),
            ("find_phone", "Find my phone", "Ring it from this PC"),
            ("battery", "Battery updates", "Show level and charging"),
            ("clipboard", "Clipboard sync", "Share text and images"),
            ("remote_input", "Remote input", "Phone touchpad and keyboard"),
            ("remote_commands", "Remote commands", "Allowlisted actions only"),
            ("screen_mirror", "Screen mirror & apps", "Launch Android apps & webcam"),
            ("calls", "Calls & Contacts", "Place/answer calls & caller names"),
            ("sms", "SMS messaging", "Read threads & send standard SMS"),
            ("filesystem_mount", "Filesystem mount & sync", "Mount phone folder + two-way folder sync"),
        ]
        self.cap_switches: dict[str, Gtk.Switch] = {}
        for idx, (key, title_txt, sub_txt) in enumerate(cap_specs):
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
            row.add_css_class("pb-pad-row")
            if idx > 0:
                row.add_css_class("pb-row-divider")

            txt_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
            txt_box.set_hexpand(True)
            t_lbl = Gtk.Label(label=title_txt, xalign=0)
            t_lbl.add_css_class("pb-title-sm")
            s_lbl = Gtk.Label(label=sub_txt, xalign=0)
            s_lbl.add_css_class("pb-muted")
            txt_box.append(t_lbl)
            txt_box.append(s_lbl)
            row.append(txt_box)

            sw = Gtk.Switch()
            sw.add_css_class("pb-switch")
            sw.set_valign(Gtk.Align.CENTER)
            sw.connect("notify::active", lambda w, _p, k=key: self._on_cap_toggled(k, w.get_active()))
            self.cap_switches[key] = sw
            row.append(sw)
            caps_card.append(row)

        left_col.append(caps_card)
        cols.append(left_col)

        # Right column: PAIR A NEW PHONE
        qr_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=16)
        qr_card.add_css_class("pb-card")
        qr_card.add_css_class("pb-pad-card")
        qr_card.set_size_request(290, -1)
        qr_card.set_valign(Gtk.Align.START)

        q_hdr = Gtk.Label(label="PAIR A NEW PHONE", xalign=0.5)
        q_hdr.add_css_class("pb-micro-label")
        qr_card.append(q_hdr)

        self.qr_area = QrDrawingArea()
        self.qr_area.set_valign(Gtk.Align.CENTER)
        qr_card.append(self.qr_area)

        self.qr_caption = Gtk.Label(
            label="Scan this code with the\nPhoneBridge app on your phone.",
            xalign=0.5,
        )
        self.qr_caption.add_css_class("pb-muted")
        self.qr_caption.set_justify(Gtk.Justification.CENTER)
        qr_card.append(self.qr_caption)

        cols.append(qr_card)
        inner.append(cols)
        return page

    # ------------------------------------------------------------ UI Helpers

    def _page_container(self) -> tuple[Gtk.ScrolledWindow, Gtk.Box]:
        sw = Gtk.ScrolledWindow()
        sw.set_overlay_scrolling(False)
        sw.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        sw.set_hexpand(True)
        sw.set_vexpand(True)

        clamp = Adw.Clamp()
        clamp.set_maximum_size(1080)
        clamp.set_tightening_threshold(800)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=16)
        box.set_margin_top(24)
        box.set_margin_bottom(24)
        box.set_margin_start(28)
        box.set_margin_end(28)
        clamp.set_child(box)
        sw.set_child(clamp)
        return sw, box

    def _clear_box(self, box: Gtk.Box) -> None:
        child = box.get_first_child()
        while child is not None:
            nxt = child.get_next_sibling()
            box.remove(child)
            child = nxt

    def _show_toast(self, msg: str) -> None:
        self.toast_label.set_label(msg)
        self.toast_label.set_visible(True)
        if self._toast_timer:
            GLib.source_remove(self._toast_timer)
        self._toast_timer = GLib.timeout_add(2800, self._hide_toast)

    def _hide_toast(self) -> bool:
        self.toast_label.set_visible(False)
        self._toast_timer = 0
        return False

    # -------------------------------------------------------------- Async IPC

    def _run_ipc(self, payload: dict[str, Any], on_done: Callable[[dict[str, Any]], None]) -> None:
        def worker() -> None:
            try:
                res = ipc_call(payload)
            except Exception as exc:
                res = {"type": "error", "message": str(exc)}
            GLib.idle_add(lambda: on_done(res) and False)

        threading.Thread(target=worker, daemon=True).start()

    def _on_tick(self) -> bool:
        self.refresh_all()
        return True

    def refresh_all(self) -> None:
        def worker() -> None:
            try:
                devs_res = ipc_call({"cmd": "list_devices"})
                notif_res = ipc_call({"cmd": "list_notifications"})
                tx_res = ipc_call({"cmd": "list_transfers"})
                act_res = ipc_call({"cmd": "list_activity"})
                media_res = ipc_call({"cmd": "media_status", "endpoint_id": self.selected_ep})
                apps_res = ipc_call({"cmd": "list_apps", "endpoint_id": None})
                sess_res = ipc_call({"cmd": "list_scrcpy_sessions"})
                v4l2_res = ipc_call({"cmd": "list_v4l2_sinks"})
                tel_res = ipc_call({"cmd": "telephony_status"})
                contacts_res = ipc_call({"cmd": "list_contacts", "endpoint_id": None})
                threads_res = ipc_call({"cmd": "list_sms_threads", "endpoint_id": self.selected_ep, "refresh": False})
                msgs_res = (
                    ipc_call({
                        "cmd": "list_sms_messages",
                        "endpoint_id": self.selected_ep,
                        "thread_id": self.selected_sms_thread_id,
                        "refresh": False,
                    })
                    if self.selected_sms_thread_id is not None
                    else {"type": "sms_messages", "thread_id": -1, "messages": []}
                )
                sync_res = ipc_call({"cmd": "sync_status"})
                GLib.idle_add(
                    lambda: self._apply_snapshot(
                        devs_res, notif_res, tx_res, act_res, media_res, apps_res, sess_res, v4l2_res,
                        tel_res, contacts_res, threads_res, msgs_res, sync_res,
                    )
                    and False
                )
            except Exception:
                pass

        threading.Thread(target=worker, daemon=True).start()

    def _active_device(self) -> dict[str, Any] | None:
        active = [d for d in self.devices if not d.get("revoked")]
        if not active:
            return None
        for d in active:
            if d["endpoint_id"] == self.selected_ep:
                return d
        self.selected_ep = active[0]["endpoint_id"]
        return active[0]

    def _apply_snapshot(
        self,
        devs_res: dict[str, Any],
        notif_res: dict[str, Any],
        tx_res: dict[str, Any],
        act_res: dict[str, Any],
        media_res: dict[str, Any],
        apps_res: dict[str, Any],
        sess_res: dict[str, Any],
        v4l2_res: dict[str, Any],
        tel_res: dict[str, Any],
        contacts_res: dict[str, Any],
        threads_res: dict[str, Any],
        msgs_res: dict[str, Any],
        sync_res: dict[str, Any] | None = None,
    ) -> None:
        self._sync_status = sync_res.get("status") if sync_res and sync_res.get("type") == "sync_status" else None
        if devs_res.get("type") == "devices":
            self.devices = devs_res.get("devices", [])
        active_list = [d for d in self.devices if not d.get("revoked")]
        connected_count = sum(1 for d in active_list if d.get("connected"))
        noun = "phone" if connected_count == 1 else "phones"
        self.sidebar_count_lbl.set_label(f"{connected_count} {noun} connected")

        dev = self._active_device()
        self._update_status_pills(dev)
        self._update_overview(dev, act_res.get("items", []))
        self._update_media(media_res)
        self._update_notifications(notif_res.get("notifications", []))
        self._update_files(dev, tx_res.get("transfers", []))
        self._update_apps_page(dev, apps_res, sess_res, v4l2_res)
        self._update_calls_page(dev, tel_res, contacts_res, threads_res, msgs_res)
        self._update_devices_page(dev)

    def _update_status_pills(self, dev: dict[str, Any] | None) -> None:
        if dev and dev.get("connected"):
            rtt = dev.get("last_rtt_ms")
            route_word = "Iroh direct" if dev.get("link_kind") == "IrohDirect" else "Iroh relay"
            rtt_part = f" · {rtt} ms" if rtt is not None else ""
            long_txt = f"● Connected · {route_word}{rtt_part}"
            short_txt = f"● Connected{rtt_part}"
            for pill, txt in (
                (self.ov_status_pill, long_txt),
                (self.act_status_pill, short_txt),
                (self.files_status_pill, short_txt),
                (self.apps_status_pill, short_txt),
                (self.calls_status_pill, short_txt),
            ):
                pill.set_label(txt)
                pill.remove_css_class("pb-pill-off")
                pill.add_css_class("pb-pill-ok")
        else:
            txt = "● Offline" if dev else "● Not paired"
            for pill in (self.ov_status_pill, self.act_status_pill, self.files_status_pill, self.apps_status_pill, self.calls_status_pill):
                pill.set_label(txt)
                pill.remove_css_class("pb-pill-ok")
                pill.add_css_class("pb-pill-off")

    def _update_overview(self, dev: dict[str, Any] | None, activities: list[dict[str, Any]]) -> None:
        if dev:
            batt = dev.get("battery")
            self.battery_ring.update_state(
                batt["level"] if batt else None,
                bool(batt["charging"]) if batt else False,
            )
            self.ov_dev_name.set_label(dev.get("name", "Phone"))
            seen = format_last_seen(dev.get("last_seen_unix_ms"), bool(dev.get("connected")))
            self.ov_dev_sub.set_label(f"Paired with {self.hostname} · last seen {seen}")
            rtt = dev.get("last_rtt_ms")
            self.ov_latency_val.set_label(f"{rtt} ms" if rtt is not None else "— ms")
            r_title, r_sub = format_route(dev.get("link_kind"), bool(dev.get("connected")))
            self.ov_route_val.set_label(r_title)
            self.ov_route_sub.set_label(r_sub)
            self.ov_ep_val.set_label(short_id(dev["endpoint_id"]))
        else:
            self.battery_ring.update_state(None, False)
            self.ov_dev_name.set_label("No paired phone")
            self.ov_dev_sub.set_label("Click '+ Pair new phone' to connect")
            self.ov_latency_val.set_label("— ms")
            self.ov_route_val.set_label("Offline")
            self.ov_route_sub.set_label("Waiting for peer")
            self.ov_ep_val.set_label("—")

        fp = [(a.get("timestamp_ms"), a.get("summary")) for a in activities[:8]]
        if fp == self._activity_fingerprint:
            return
        self._activity_fingerprint = fp
        self._clear_box(self.activity_list_box)
        if not activities:
            empty = Gtk.Label(
                label="Nothing yet. Pings, notifications and transfers will show up here.",
                xalign=0,
            )
            empty.add_css_class("pb-muted")
            self.activity_list_box.append(empty)
            return

        for idx, item in enumerate(activities[:8]):
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
            if idx > 0:
                row.add_css_class("pb-row-divider")
                row.set_margin_top(4)
            lbl = Gtk.Label(label=item.get("summary", ""), xalign=0)
            lbl.add_css_class("pb-title-sm")
            lbl.set_hexpand(True)
            age = Gtk.Label(label=format_age(item.get("timestamp_ms")))
            age.add_css_class("pb-muted")
            row.append(lbl)
            row.append(age)
            self.activity_list_box.append(row)

    def _update_media(self, media_res: dict[str, Any]) -> None:
        pm = media_res.get("phone")
        if pm and pm.get("title"):
            self.media_title_lbl.set_label(pm["title"])
            self.media_artist_lbl.set_label(pm.get("artist") or pm.get("player_name", ""))
            dur = pm.get("duration_ms") or 0
            pos = pm.get("position_ms") or 0
            frac = max(0.0, min(1.0, pos / dur)) if dur > 0 else (0.35 if pm.get("playing") else 0.0)
            self.media_progress.set_fraction(frac)
            self.media_play_btn.set_label("Pause" if pm.get("playing") else "Play")
        else:
            self.media_title_lbl.set_label("Nothing playing on phone")
            self.media_artist_lbl.set_label("Start playback on your phone")
            self.media_progress.set_fraction(0.0)
            self.media_play_btn.set_label("Play")

    def _update_notifications(self, items: list[dict[str, Any]]) -> None:
        # Preserve inline reply text/focus if user is actively typing
        focus_widget = self.get_focus()
        if isinstance(focus_widget, Gtk.Entry) and focus_widget.is_ancestor(self.notif_card):
            return

        fp = [
            (n.get("endpoint_id"), n.get("notif_id"), n.get("title"), n.get("text"), n.get("can_reply"))
            for n in items[:25]
        ]
        if fp == self._notif_fingerprint:
            return
        self._notif_fingerprint = fp
        self._clear_box(self.notif_card)

        if not items:
            empty = Gtk.Label(label="No active notifications from your phone.", xalign=0)
            empty.add_css_class("pb-muted")
            empty.set_margin_top(20)
            empty.set_margin_bottom(20)
            empty.set_margin_start(20)
            empty.set_margin_end(20)
            self.notif_card.append(empty)
            return

        for idx, n in enumerate(items[:25]):
            wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
            if idx > 0:
                wrap.add_css_class("pb-row-divider")
            wrap.set_margin_top(14)
            wrap.set_margin_bottom(14)
            wrap.set_margin_start(20)
            wrap.set_margin_end(20)

            top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
            app_name = n.get("app_name") or "App"
            top.append(AvatarBadge(app_name))

            mid = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
            mid.set_hexpand(True)
            title_line = n.get("title") or app_name
            if title_line != app_name and app_name:
                header_str = f"{app_name} · {title_line}"
            else:
                header_str = title_line
            t_lbl = Gtk.Label(label=header_str, xalign=0)
            t_lbl.add_css_class("pb-title-sm")
            t_lbl.set_ellipsize(Pango.EllipsizeMode.END)

            body_lbl = Gtk.Label(label=n.get("text") or "", xalign=0)
            body_lbl.add_css_class("pb-muted")
            body_lbl.set_wrap(True)
            mid.append(t_lbl)
            mid.append(body_lbl)
            top.append(mid)

            right = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            right.set_valign(Gtk.Align.START)
            age_lbl = Gtk.Label(label=format_age(n.get("posted_at_ms")))
            age_lbl.add_css_class("pb-muted")
            dismiss_btn = Gtk.Button(label="×")
            dismiss_btn.add_css_class("pb-btn-ghost")
            dismiss_btn.set_tooltip_text("Dismiss notification")
            dismiss_btn.connect(
                "clicked",
                lambda _b, ep=n["endpoint_id"], nid=n["notif_id"]: self._do_dismiss(ep, nid),
            )
            right.append(age_lbl)
            right.append(dismiss_btn)
            top.append(right)
            wrap.append(top)

            if n.get("can_reply"):
                r_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                r_box.set_margin_start(48)
                entry = Gtk.Entry(placeholder_text="Write an inline reply...")
                entry.add_css_class("pb-entry")
                entry.set_hexpand(True)
                send_btn = Gtk.Button(label="Reply")
                send_btn.add_css_class("pb-btn")

                def do_send(_w: Any, e=entry, ep=n["endpoint_id"], nid=n["notif_id"]) -> None:
                    txt = e.get_text().strip()
                    if not txt:
                        return
                    e.set_text("")
                    self._do_reply(ep, nid, txt)

                entry.connect("activate", do_send)
                send_btn.connect("clicked", do_send)
                r_box.append(entry)
                r_box.append(send_btn)
                wrap.append(r_box)

            self.notif_card.append(wrap)

    def _update_files(self, dev: dict[str, Any] | None, transfers: list[dict[str, Any]]) -> None:
        if dev:
            self.drop_title_lbl.set_label(f"Drop files to send to {dev.get('name', 'phone')}")
            ft_enabled = bool(dev.get("capabilities", {}).get("file_transfer"))
            self.files_warn_banner.set_visible(not ft_enabled)
        else:
            self.drop_title_lbl.set_label("Drop files to send to phone")
            self.files_warn_banner.set_visible(False)

        transfers_sorted = sorted(transfers, key=lambda t: t.get("transfer_id", ""), reverse=True)[:12]
        fp = [
            (
                t.get("transfer_id"),
                t.get("bytes_done"),
                t.get("total_bytes"),
                t.get("state"),
                t.get("direction"),
            )
            for t in transfers_sorted
        ]
        if fp == self._transfer_fingerprint:
            return
        self._transfer_fingerprint = fp
        self._clear_box(self.transfers_card)

        if not transfers_sorted:
            empty = Gtk.Label(label="No recent file transfers yet.", xalign=0)
            empty.add_css_class("pb-muted")
            self.transfers_card.append(empty)
            return

        for t in transfers_sorted:
            row = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
            name_lbl = Gtk.Label(label=t.get("file_name", "file"), xalign=0)
            name_lbl.add_css_class("pb-title-sm")
            name_lbl.set_hexpand(True)
            top.append(name_lbl)

            total = max(1, int(t.get("total_bytes") or 0))
            done = int(t.get("bytes_done") or 0)
            pct = min(100, int((done * 100) / total))
            state = t.get("state", "active")
            direction = t.get("direction", "receive")
            verb = "Sending" if direction == "send" else "Receiving"
            done_verb = "Sent" if direction == "send" else "Received"

            st_lbl = Gtk.Label()
            if state == "completed":
                st_lbl.set_label(f"{done_verb} · verified")
                st_lbl.set_markup(f'<span foreground="#A9BE8A" weight="600">{done_verb} · verified</span>')
            elif state in ("failed", "rejected"):
                err = GLib.markup_escape_text(t.get("error") or state)
                st_lbl.set_markup(f'<span foreground="#EE9A8F">{err}</span>')
            else:
                st_lbl.set_label(f"{verb} · {pct}%")
                st_lbl.add_css_class("pb-muted")
            top.append(st_lbl)
            row.append(top)

            pb = Gtk.ProgressBar()
            pb.add_css_class("pb-progress")
            pb.set_fraction(1.0 if state == "completed" else max(0.0, min(1.0, done / total)))
            row.append(pb)
            self.transfers_card.append(row)

    def _update_apps_page(
        self,
        dev: dict[str, Any] | None,
        apps_res: dict[str, Any],
        sess_res: dict[str, Any],
        v4l2_res: dict[str, Any],
    ) -> None:
        if dev:
            sm_on = bool(dev.get("capabilities", {}).get("screen_mirror"))
            self.apps_warn_banner.set_visible(not sm_on)
        else:
            self.apps_warn_banner.set_visible(False)

        loopback_loaded = bool(v4l2_res.get("loopback_loaded"))
        sinks = v4l2_res.get("sinks", [])
        v4l2_fp = (loopback_loaded, tuple((s.get("device_path"), s.get("label"), s.get("is_loopback")) for s in sinks))
        if v4l2_fp != self._v4l2_fingerprint:
            self._v4l2_fingerprint = v4l2_fp
            labels = ["Preview window"]
            values: list[str | None] = [None]
            for s in sinks:
                if s.get("is_loopback"):
                    labels.append(f"{s['device_path']} ({s.get('label', 'loopback')})")
                    values.append(s["device_path"])
            self.v4l2_sink_values = values
            self.cam_sink_dd.set_model(Gtk.StringList.new(labels))
            if len(values) > 1:
                self.cam_sink_dd.set_selected(1)
            help_txt = v4l2_res.get("help")
            if help_txt:
                self.webcam_help_lbl.set_label(help_txt)
            else:
                self.webcam_help_lbl.set_label("v4l2loopback active — virtual webcam sinks ready.")

        sessions = sess_res.get("sessions", [])
        sess_fp = [(s.get("session_id"), s.get("pid"), s.get("label")) for s in sessions]
        if sess_fp != self._sessions_fingerprint:
            self._sessions_fingerprint = sess_fp
            self._clear_box(self.sessions_box)
            if not sessions:
                none_lbl = Gtk.Label(label="No active scrcpy sessions.", xalign=0)
                none_lbl.add_css_class("pb-muted")
                self.sessions_box.append(none_lbl)
            else:
                for s in sessions:
                    row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
                    row.add_css_class("pb-row-divider")
                    info_txt = f"{s.get('label', 'scrcpy')}  ·  pid {s.get('pid')}  ·  {s.get('window_class') or s.get('target')}"
                    lbl = Gtk.Label(label=info_txt, xalign=0)
                    lbl.add_css_class("pb-title-sm")
                    lbl.set_hexpand(True)
                    lbl.set_ellipsize(Pango.EllipsizeMode.END)
                    stop_btn = Gtk.Button(label="Stop")
                    stop_btn.add_css_class("pb-btn")
                    stop_btn.connect("clicked", lambda _b, sid=s["session_id"]: self._stop_scrcpy(sid))
                    row.append(lbl)
                    row.append(stop_btn)
                    self.sessions_box.append(row)

        apps = apps_res.get("apps", [])
        apps_fp = tuple((a.get("package_name"), a.get("label"), a.get("icon_path")) for a in apps)
        if apps_fp != self._apps_fingerprint:
            self._apps_fingerprint = apps_fp
            self.synced_apps = apps
            self._render_apps_list()

    def _render_apps_list(self) -> None:
        query = self.app_search_entry.get_text().strip().lower() if hasattr(self, "app_search_entry") else ""
        filtered = [
            a for a in self.synced_apps
            if not query or query in a.get("label", "").lower() or query in a.get("package_name", "").lower()
        ]
        self.apps_count_lbl.set_label(f"ANDROID APPS ({len(filtered)})")
        self._clear_box(self.apps_list_card)

        if not filtered:
            msg = (
                "No synced apps yet. Enable 'Screen mirror & apps' and click 'Sync apps'."
                if not self.synced_apps
                else "No apps match filter."
            )
            empty = Gtk.Label(label=msg, xalign=0)
            empty.add_css_class("pb-muted")
            empty.set_margin_top(20)
            empty.set_margin_bottom(20)
            empty.set_margin_start(20)
            empty.set_margin_end(20)
            self.apps_list_card.append(empty)
            return

        for idx, app in enumerate(filtered[:80]):
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
            row.add_css_class("pb-pad-row")
            if idx > 0:
                row.add_css_class("pb-row-divider")

            icon_path = app.get("icon_path")
            if icon_path and os.path.isfile(icon_path):
                img = Gtk.Image.new_from_file(icon_path)
            else:
                img = Gtk.Image.new_from_icon_name("phone-symbolic")
            img.set_pixel_size(32)
            row.append(img)

            mid = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
            mid.set_hexpand(True)
            name_lbl = Gtk.Label(label=app.get("label", app["package_name"]), xalign=0)
            name_lbl.add_css_class("pb-title-sm")
            name_lbl.set_ellipsize(Pango.EllipsizeMode.END)
            pkg_lbl = Gtk.Label(label=app["package_name"], xalign=0)
            pkg_lbl.add_css_class("pb-mono")
            pkg_lbl.add_css_class("pb-muted")
            pkg_lbl.set_ellipsize(Pango.EllipsizeMode.END)
            mid.append(name_lbl)
            mid.append(pkg_lbl)
            row.append(mid)

            launch_btn = Gtk.Button(label="Launch")
            launch_btn.add_css_class("pb-btn")
            launch_btn.set_valign(Gtk.Align.CENTER)
            launch_btn.connect(
                "clicked",
                lambda _b, pkg=app["package_name"]: self._on_launch_app_clicked(pkg),
            )
            row.append(launch_btn)
            self.apps_list_card.append(row)

    def _on_enable_screen_mirror(self, _btn: Gtk.Button) -> None:
        dev = self._active_device()
        if not dev:
            return
        self._run_ipc(
            {
                "cmd": "set_capability",
                "endpoint_id": dev["endpoint_id"],
                "capability": "screen_mirror",
                "enabled": True,
            },
            lambda _r: self._show_toast("Enabled Screen mirror & apps") or self.refresh_all(),
        )

    def _on_sync_apps_clicked(self, _btn: Gtk.Button) -> None:
        self._run_ipc(
            {"cmd": "sync_apps", "endpoint_id": self.selected_ep},
            lambda r: self._show_toast(r.get("message", "Synced")) or self.refresh_all(),
        )

    def _on_launch_app_clicked(self, pkg: str) -> None:
        self._run_ipc(
            {"cmd": "launch_app", "endpoint_id": self.selected_ep, "package_name": pkg},
            lambda r: self._show_toast(r.get("message", "Launched")) or self.refresh_all(),
        )

    def _on_start_mirror_clicked(self, _btn: Gtk.Button) -> None:
        self._run_ipc(
            {"cmd": "start_mirror", "endpoint_id": self.selected_ep, "keep_awake": True},
            lambda r: self._show_toast(r.get("message", "Mirror started")) or self.refresh_all(),
        )

    def _on_start_webcam_clicked(self, _btn: Gtk.Button) -> None:
        facing = "front" if self.cam_facing_dd.get_selected() == 1 else "back"
        sink_idx = int(self.cam_sink_dd.get_selected())
        sink = self.v4l2_sink_values[sink_idx] if 0 <= sink_idx < len(self.v4l2_sink_values) else None
        self._run_ipc(
            {
                "cmd": "start_webcam",
                "endpoint_id": self.selected_ep,
                "v4l2_sink": sink,
                "facing": facing,
                "camera_size": None,
                "preview_window": sink is None,
            },
            lambda r: self._show_toast(r.get("message", "Webcam started")) or self.refresh_all(),
        )

    def _stop_scrcpy(self, session_id: str | None) -> None:
        self._run_ipc(
            {"cmd": "stop_scrcpy", "session_id": session_id},
            lambda r: self._show_toast(r.get("message", "Stopped")) or self.refresh_all(),
        )

    def _update_calls_page(
        self,
        dev: dict[str, Any] | None,
        tel_res: dict[str, Any],
        contacts_res: dict[str, Any],
        threads_res: dict[str, Any],
        msgs_res: dict[str, Any],
    ) -> None:
        if dev:
            caps = dev.get("capabilities", {})
            self.calls_warn_banner.set_visible(not (caps.get("calls") and caps.get("sms")))
        else:
            self.calls_warn_banner.set_visible(False)

        if contacts_res.get("type") == "contacts":
            self.synced_contacts = contacts_res.get("contacts", [])
            self._render_contact_suggestions()

        snap = tel_res.get("snapshot", {}) if tel_res.get("type") == "telephony_status" else {}
        target = snap.get("audio_target", "phone")
        media_target = snap.get("media_audio_target", "phone")
        bt_conn = bool(snap.get("bluetooth_connected", False))
        a2dp_conn = bool(snap.get("a2dp_connected", False))

        self._set_segmented_choice(self.audio_phone_btn, self.audio_laptop_btn, target)
        self._set_segmented_choice(self.ov_call_phone_btn, self.ov_call_laptop_btn, target)
        self._set_segmented_choice(self.ov_media_phone_btn, self.ov_media_laptop_btn, media_target)
        if bt_conn:
            media_desc = "Media: Laptop speakers" if a2dp_conn else "Media: Phone"
            call_desc = f"Calls: {target.capitalize()}"
            self.ov_bt_audio_lbl.set_label(f"Bluetooth connected · {media_desc} · {call_desc}")
        else:
            self.ov_bt_audio_lbl.set_label(
                f"Bluetooth disconnected · Default: Media={media_target.capitalize()}, Calls={target.capitalize()}"
            )

        gw = snap.get("gateway_path")
        sco = snap.get("sco_state") or "idle"
        calls = snap.get("calls", [])
        tel_fp = (gw, sco, target, media_target, bt_conn, a2dp_conn, tuple((c.get("call_path"), c.get("state"), c.get("contact_name")) for c in calls))
        if tel_fp != self._tel_fingerprint:
            self._tel_fingerprint = tel_fp
            if gw:
                self.tel_status_lbl.set_label(
                    f"HFP ready: {gw} · Calls: {target.capitalize()} (SCO: {sco}) · Media: {media_target.capitalize()}"
                )
            else:
                self.tel_status_lbl.set_label(
                    "No Bluetooth HFP gateway active. Pair & connect phone Bluetooth for laptop call audio."
                )
            if calls:
                c = calls[0]
                who = c.get("contact_name") or c.get("phone_number") or "Unknown"
                num = c.get("phone_number") or ""
                extra = f" ({num})" if who != num and num else ""
                self.active_call_lbl.set_label(f"{who}{extra} · {c.get('state', '')}")
                self.answer_call_btn.set_visible(c.get("state") in ("incoming", "waiting"))
                self.active_call_box.set_visible(True)
            else:
                self.active_call_box.set_visible(False)

        threads = threads_res.get("threads", []) if threads_res.get("type") == "sms_threads" else []
        self.synced_threads = threads
        th_fp = [(t.get("thread_id"), t.get("date_ms"), t.get("unread_count"), t.get("snippet")) for t in threads[:40]]
        if th_fp != self._threads_fingerprint:
            self._threads_fingerprint = th_fp
            self._clear_box(self.sms_threads_box)
            if not threads:
                empty = Gtk.Label(label="No SMS threads yet.\nEnable SMS & grant phone permissions.", xalign=0)
                empty.add_css_class("pb-muted")
                empty.set_margin_top(16)
                empty.set_margin_start(14)
                empty.set_margin_end(14)
                empty.set_wrap(True)
                self.sms_threads_box.append(empty)
            else:
                for idx, t in enumerate(threads[:40]):
                    btn = Gtk.Button()
                    btn.add_css_class("pb-nav-btn")
                    if t.get("thread_id") == self.selected_sms_thread_id:
                        btn.add_css_class("pb-nav-active")
                    col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
                    top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
                    title_txt = t.get("contact_name") or t.get("address") or "Unknown"
                    lbl = Gtk.Label(label=title_txt, xalign=0)
                    lbl.add_css_class("pb-title-sm")
                    lbl.set_hexpand(True)
                    lbl.set_ellipsize(Pango.EllipsizeMode.END)
                    top.append(lbl)
                    unread = int(t.get("unread_count") or 0)
                    if unread > 0:
                        badge = Gtk.Label(label=str(unread))
                        badge.add_css_class("pb-pill-ok")
                        top.append(badge)
                    snip = Gtk.Label(label=t.get("snippet") or "", xalign=0)
                    snip.add_css_class("pb-muted")
                    snip.set_ellipsize(Pango.EllipsizeMode.END)
                    col.append(top)
                    col.append(snip)
                    btn.set_child(col)
                    if idx > 0:
                        btn.set_margin_top(2)
                    btn.connect("clicked", lambda _b, item=t: self._on_select_sms_thread(item))
                    self.sms_threads_box.append(btn)

        if msgs_res.get("type") == "sms_messages" and msgs_res.get("thread_id") == self.selected_sms_thread_id:
            msgs = msgs_res.get("messages", [])
            msg_fp = (self.selected_sms_thread_id, tuple((m.get("id"), m.get("date_ms"), m.get("outgoing")) for m in msgs))
            if msg_fp != self._msgs_fingerprint:
                self._msgs_fingerprint = msg_fp
                self._clear_box(self.sms_messages_box)
                if not msgs:
                    empty = Gtk.Label(label="No messages in this thread.", xalign=0)
                    empty.add_css_class("pb-muted")
                    self.sms_messages_box.append(empty)
                else:
                    for m in msgs:
                        wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
                        outgoing = bool(m.get("outgoing"))
                        wrap.set_halign(Gtk.Align.END if outgoing else Gtk.Align.START)
                        wrap.add_css_class("pb-msg-out" if outgoing else "pb-msg-in")
                        who = Gtk.Label(label="You" if outgoing else (self.selected_sms_address or "Them"), xalign=0)
                        who.add_css_class("pb-micro-label")
                        txt_lbl = Gtk.Label(label=m.get("body") or "", xalign=0)
                        txt_lbl.set_wrap(True)
                        txt_lbl.set_max_width_chars(52)
                        txt_lbl.add_css_class("pb-title-sm" if outgoing else "pb-body")
                        wrap.append(who)
                        wrap.append(txt_lbl)
                        self.sms_messages_box.append(wrap)

    def _render_contact_suggestions(self) -> None:
        if not hasattr(self, "contact_suggestions_box"):
            return
        focus_widget = self.get_focus()
        q = self.dial_entry.get_text().strip().lower()
        self._clear_box(self.contact_suggestions_box)
        if not q or not self.synced_contacts:
            return
        matches = [
            c for c in self.synced_contacts
            if q in c.get("display_name", "").lower() or q in c.get("phone_number", "").lower()
        ][:4]
        for c in matches:
            btn = Gtk.Button(label=f"{c['display_name']} ({c['phone_number']})")
            btn.add_css_class("pb-btn")
            btn.connect(
                "clicked",
                lambda _b, num=c["phone_number"]: self.dial_entry.set_text(num),
            )
            self.contact_suggestions_box.append(btn)
        if focus_widget is self.dial_entry:
            self.dial_entry.grab_focus()

    def _on_enable_calls_sms(self, _btn: Gtk.Button) -> None:
        dev = self._active_device()
        if not dev:
            return
        ep = dev["endpoint_id"]
        self._run_ipc(
            {"cmd": "set_capability", "endpoint_id": ep, "capability": "calls", "enabled": True},
            lambda _r: self._run_ipc(
                {"cmd": "set_capability", "endpoint_id": ep, "capability": "sms", "enabled": True},
                lambda _r2: self._show_toast("Enabled Calls & SMS") or self.refresh_all(),
            ),
        )

    def _on_refresh_calls_sms(self, _btn: Gtk.Button) -> None:
        self._run_ipc(
            {"cmd": "sync_contacts", "endpoint_id": self.selected_ep},
            lambda _r: None,
        )
        self._run_ipc(
            {"cmd": "list_sms_threads", "endpoint_id": self.selected_ep, "refresh": True},
            lambda _r: self._show_toast("Refreshed Calls & SMS") or self.refresh_all(),
        )

    @staticmethod
    def _set_segmented_choice(phone_btn: Gtk.Button, laptop_btn: Gtk.Button, target: str) -> None:
        if target == "laptop":
            phone_btn.remove_css_class("pb-btn-accent")
            phone_btn.add_css_class("pb-btn")
            laptop_btn.remove_css_class("pb-btn")
            laptop_btn.add_css_class("pb-btn-accent")
        else:
            laptop_btn.remove_css_class("pb-btn-accent")
            laptop_btn.add_css_class("pb-btn")
            phone_btn.remove_css_class("pb-btn")
            phone_btn.add_css_class("pb-btn-accent")

    def _on_set_media_audio_target(self, target: str) -> None:
        self._run_ipc(
            {"cmd": "set_media_audio_target", "endpoint_id": self.selected_ep, "target": target},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _on_set_audio_target(self, target: str) -> None:
        self._run_ipc(
            {"cmd": "set_call_audio_target", "endpoint_id": self.selected_ep, "target": target},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _on_dial_clicked(self, _w: Any) -> None:
        raw = self.dial_entry.get_text().strip()
        if not raw:
            return
        # Allow typing a contact name cleanly if it matches a synced contact.
        for c in self.synced_contacts:
            if c.get("display_name", "").lower() == raw.lower():
                raw = c["phone_number"]
                break
        self._run_ipc(
            {"cmd": "dial_call", "endpoint_id": self.selected_ep, "number": raw},
            lambda r: self._show_toast(r.get("message", "Dialing")) or self.refresh_all(),
        )

    def _on_answer_call(self, _btn: Gtk.Button) -> None:
        self._run_ipc(
            {"cmd": "answer_call", "endpoint_id": self.selected_ep, "call_path": None},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _on_hangup_call(self, _btn: Gtk.Button) -> None:
        self._run_ipc(
            {"cmd": "hangup_call", "endpoint_id": self.selected_ep, "call_path": None},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _on_send_dtmf(self, _w: Any) -> None:
        tones = self.dtmf_entry.get_text().strip()
        if not tones:
            return
        self.dtmf_entry.set_text("")
        self._run_ipc(
            {"cmd": "send_dtmf", "endpoint_id": self.selected_ep, "tones": tones},
            lambda r: self._show_toast(r.get("message", "")),
        )

    def _on_select_sms_thread(self, thread_item: dict[str, Any]) -> None:
        tid = int(thread_item["thread_id"])
        self.selected_sms_thread_id = tid
        self.selected_sms_address = thread_item.get("address") or ""
        name = thread_item.get("contact_name") or self.selected_sms_address
        self.sms_recipient_entry.set_text(f"{name} ({self.selected_sms_address})" if name != self.selected_sms_address else self.selected_sms_address)
        self._threads_fingerprint = None
        self._msgs_fingerprint = None
        self._run_ipc(
            {"cmd": "list_sms_messages", "endpoint_id": self.selected_ep, "thread_id": tid, "refresh": True},
            lambda _r: self.refresh_all(),
        )

    def _on_new_sms_clicked(self, _btn: Gtk.Button) -> None:
        self.selected_sms_thread_id = None
        self.selected_sms_address = ""
        self._threads_fingerprint = None
        self._msgs_fingerprint = None
        self._clear_box(self.sms_messages_box)
        self.sms_recipient_entry.set_text("")
        self.sms_recipient_entry.grab_focus()

    def _on_send_sms_clicked(self, _w: Any) -> None:
        recipient = self.selected_sms_address or self.sms_recipient_entry.get_text().strip()
        # Allow selecting by "Name (number)" in recipient box.
        if "(" in recipient and recipient.endswith(")"):
            recipient = recipient.rsplit("(", 1)[-1].rstrip(")").strip()
        body = self.sms_compose_entry.get_text().strip()
        if not recipient or not body:
            self._show_toast("Enter recipient number and SMS message")
            return
        self.sms_compose_entry.set_text("")
        self._run_ipc(
            {"cmd": "send_sms", "endpoint_id": self.selected_ep, "address": recipient, "body": body},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _update_devices_page(self, dev: dict[str, Any] | None) -> None:
        status = getattr(self, "_sync_status", None)
        if status:
            last_ms = status.get("last_sync_unix_ms") or 0
            last_txt = format_age(int(last_ms)) if last_ms else "never"
            cam = status.get("camera_files_backed_up", 0)
            if status.get("mounted"):
                txt = f"Mounted at {status.get('mountpoint', '')} · synced {last_txt} · {cam} camera photos · folder ~/PhoneBridge-Sync"
            else:
                txt = f"Not mounted · last synced {last_txt} · {cam} camera photos · folder ~/PhoneBridge-Sync"
            if status.get("last_error"):
                txt += f" · error: {status['last_error']}"
            self.sync_status_lbl.set_label(txt)
        self._updating_switches = True
        try:
            if dev:
                self.dev_card_name.set_label(dev.get("name", "Phone"))
                self.dev_card_ep.set_label(short_id(dev["endpoint_id"]))
                caps = dev.get("capabilities", {})
                for key, sw in self.cap_switches.items():
                    sw.set_sensitive(True)
                    sw.set_active(bool(caps.get(key, False)))
            else:
                self.dev_card_name.set_label("No paired phone")
                self.dev_card_ep.set_label("Scan the QR code to pair")
                for sw in self.cap_switches.values():
                    sw.set_active(False)
                    sw.set_sensitive(False)
        finally:
            self._updating_switches = False

    # -------------------------------------------------------------- Actions

    def _on_open_pairing(self, _btn: Gtk.Button) -> None:
        self._switch_page("devices")
        self._generate_qr()

    def _generate_qr(self) -> None:
        self.qr_caption.set_label("Generating single-use QR (2 min)...")

        def done(res: dict[str, Any]) -> None:
            if res.get("type") == "pair_offer":
                self.qr_rows = res.get("qr_rows", [])
                self.qr_area.set_rows(self.qr_rows)
                self.qr_caption.set_label(
                    "Scan this code with the\nPhoneBridge app on your phone."
                )
            else:
                self.qr_caption.set_label(res.get("message", "Unable to start pairing"))

        self._run_ipc({"cmd": "pair_start"}, done)

    def _do_ping(self) -> None:
        self._run_ipc(
            {"cmd": "ping", "endpoint_id": self.selected_ep},
            lambda r: (
                self._show_toast(f"Pong {r['rtt_ms']} ms via {r['link_kind']}")
                if r.get("type") == "pong"
                else self._show_toast(r.get("message", "Ping failed"))
            )
            or self.refresh_all(),
        )

    def _do_find(self, active: bool) -> None:
        self._run_ipc(
            {"cmd": "find_phone", "endpoint_id": self.selected_ep, "active": active},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _on_copy_endpoint_id(self, _btn: Gtk.Button) -> None:
        dev = self._active_device()
        if not dev:
            return
        display = Gdk.Display.get_default()
        if display is not None:
            display.get_clipboard().set(dev["endpoint_id"])
            self._show_toast("Copied full endpoint ID")

    def _do_media(self, action: str) -> None:
        self._run_ipc(
            {"cmd": "media_command", "endpoint_id": self.selected_ep, "action": action},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _do_reply(self, ep: str, nid: str, text: str) -> None:
        self._run_ipc(
            {"cmd": "reply_notification", "endpoint_id": ep, "notif_id": nid, "reply_text": text},
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _do_dismiss(self, ep: str, nid: str) -> None:
        self._run_ipc(
            {"cmd": "dismiss_notification", "endpoint_id": ep, "notif_id": nid},
            lambda _r: self.refresh_all(),
        )

    def _on_clear_notifications(self, _btn: Gtk.Button) -> None:
        self._run_ipc(
            {"cmd": "clear_notifications"},
            lambda r: self._show_toast("Cleared notifications") or self.refresh_all(),
        )

    def _on_enable_file_transfer(self, _btn: Gtk.Button) -> None:
        dev = self._active_device()
        if not dev:
            return
        self._run_ipc(
            {
                "cmd": "set_capability",
                "endpoint_id": dev["endpoint_id"],
                "capability": "file_transfer",
                "enabled": True,
            },
            lambda _r: self._show_toast("Enabled File transfer") or self.refresh_all(),
        )

    def _on_cap_toggled(self, key: str, enabled: bool) -> None:
        if self._updating_switches:
            return
        dev = self._active_device()
        if not dev:
            return
        self._run_ipc(
            {
                "cmd": "set_capability",
                "endpoint_id": dev["endpoint_id"],
                "capability": key,
                "enabled": enabled,
            },
            lambda r: self._show_toast(r.get("message", "")) or self.refresh_all(),
        )

    def _on_revoke_clicked(self, _btn: Gtk.Button) -> None:
        dev = self._active_device()
        if not dev:
            return
        ep = dev["endpoint_id"]
        name = dev.get("name", "this phone")
        dlg = Adw.AlertDialog.new(
            f"Revoke {name}?",
            "This immediately terminates the connection and requires scanning a new QR code to reconnect.",
        )
        dlg.add_response("cancel", "Cancel")
        dlg.add_response("revoke", "Revoke")
        dlg.set_response_appearance("revoke", Adw.ResponseAppearance.DESTRUCTIVE)
        dlg.set_default_response("cancel")

        def on_resp(_d: Adw.AlertDialog, resp: str) -> None:
            if resp == "revoke":
                self._run_ipc(
                    {"cmd": "unpair", "endpoint_id": ep},
                    lambda r: (
                        setattr(self, "selected_ep", None),
                        self._show_toast(r.get("message", "Revoked")),
                        self.refresh_all(),
                    )
                    and None,
                )

        dlg.connect("response", on_resp)
        dlg.present(self)

    def _on_choose_files(self, _btn: Gtk.Button) -> None:
        dlg = Gtk.FileDialog(title="Choose files to send")
        dlg.open_multiple(self, None, self._on_files_picked)

    def _on_files_picked(self, dlg: Gtk.FileDialog, res: Gio.AsyncResult) -> None:
        try:
            files = dlg.open_multiple_finish(res)
        except GLib.Error:
            return
        paths = []
        for i in range(files.get_n_items()):
            f = files.get_item(i)
            p = f.get_path() if f else None
            if p:
                paths.append(p)
        self._send_paths(paths)

    def _on_drag_enter(self, _target: Gtk.DropTarget, _x: float, _y: float) -> Gdk.DragAction:
        self.dropzone.add_css_class("pb-drop-hover")
        return Gdk.DragAction.COPY

    def _on_drag_leave(self, _target: Gtk.DropTarget) -> None:
        self.dropzone.remove_css_class("pb-drop-hover")

    def _on_drop_files(self, _target: Gtk.DropTarget, value: Any, _x: float, _y: float) -> bool:
        self.dropzone.remove_css_class("pb-drop-hover")
        if isinstance(value, Gdk.FileList):
            paths = [f.get_path() for f in value.get_files() if f.get_path()]
            if paths:
                self._send_paths(paths)
                return True
        return False

    def _send_paths(self, paths: list[str]) -> None:
        for p in paths:
            self._run_ipc(
                {"cmd": "send_file", "endpoint_id": self.selected_ep, "path": p},
                lambda r, name=os.path.basename(p): (
                    self._show_toast(f"Sending {name}...")
                    if r.get("type") != "error"
                    else self._show_toast(r.get("message", "Send failed"))
                )
                or self.refresh_all(),
            )

    def _on_open_folder(self, _btn: Gtk.Button) -> None:
        folder = str(downloads_dir())
        subprocess.Popen(["xdg-open", folder], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class PhoneBridgeApp(Adw.Application):
    def __init__(self) -> None:
        super().__init__(application_id="com.phonebridge.desktop")

    def do_activate(self) -> None:
        Adw.StyleManager.get_default().set_color_scheme(Adw.ColorScheme.FORCE_DARK)
        provider = Gtk.CssProvider()
        provider.load_from_data(APP_CSS.encode("utf-8"))
        display = Gdk.Display.get_default()
        if display is not None:
            # USER priority is required: a system-wide ~/.config/gtk-4.0/gtk.css
            # also sits at USER origin, and at APPLICATION priority libadwaita's
            # button/entry background gradients override our accent/entry
            # backgrounds (teal buttons rendered transparent with dark text).
            Gtk.StyleContext.add_provider_for_display(
                display,
                provider,
                Gtk.STYLE_PROVIDER_PRIORITY_USER,
            )
        win = self.props.active_window
        if win is None:
            win = PhoneBridgeWindow(self)
        win.present()


if __name__ == "__main__":
    app = PhoneBridgeApp()
    sys.exit(app.run(sys.argv))
