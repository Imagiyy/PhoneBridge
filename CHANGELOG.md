# Changelog

All notable changes to PhoneBridge are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.7] - 2026-12-16

### Fixed
- Enforce a single active laptop connection at a time on Android: pairing or switching via **Connect** in the **Devices** tab disconnects any other paired laptop and persists the selected laptop in `active_peer.txt`.
- Fixed remote control (touchpad, keyboard, remote commands), file transfers, and media commands silently failing when 2+ laptops are paired (`resolve_peer(None)` now resolves to the active laptop).
- Made Android `PhoneBridgeCore::start()` non-blocking on `iroh` relay discovery so offline Bluetooth RFCOMM starts immediately.

## [0.1.6] - 2026-12-16

### Fixed
- Run all `phonectl doctor` subsystem checks concurrently with 3-second per-check timeouts (and 15-second CLI IPC timeout), preventing `phonectl doctor` from hanging on unresponsive D-Bus or PipeWire services.
- Added 3-second D-Bus timeouts to `TelephonyManager::refresh_from_dbus` and `MediaAudioManager::fetch_phone_devices`, and released the peers write lock before closing a revoked link.

## [0.1.5] - 2026-12-16

### Fixed
- Replaced Cairo `Gtk.DrawingArea` QR rendering with pure GTK 4 `Gdk.MemoryTexture` + `Gtk.Picture` so the pairing QR code renders reliably on Ubuntu and Linux systems even without `python3-gi-cairo`.
- Added pure-GTK fallback rendering for `BatteryRingWidget` and `AvatarBadge` when `gi.require_foreign("cairo")` is unavailable, and updated `scripts/install-release.sh` to check `gi.require_foreign("cairo")`.

## [0.1.4] - 2026-12-16

### Fixed
- Do not block `phoned` Unix IPC socket startup on `iroh` relay discovery (`node.online()` now runs asynchronously in the background), so QR and pairing code generation work immediately even offline or behind restrictive networks.
- Added **Copy code** and **New code** buttons to the desktop GUI pairing card and a **Paste** button to the Android **Devices** tab for pairing without a camera.

## [0.1.3] - 2026-12-16

### Changed
- Removed 6 redundant pre-resized PNG desktop icons (`32x32` through `512x512`) in favor of the single scalable SVG (`desktop/icons/hicolor/scalable/apps/phonebridge.svg`).
- Desktop install scripts now clean up legacy `phonebridge.png` files during upgrades.

## [0.1.2] - 2026-12-16

### Fixed
- Added `Adw.HeaderBar` inside an `Adw.ToolbarView` in the desktop GUI so minimize, maximize, and close window buttons appear natively on Ubuntu/GNOME and other desktop environments.
- Desktop GUI now auto-starts `phoned` (via `systemctl --user start phoned.service` or direct binary spawn) if the IPC socket is not running yet, and surfaces daemon-offline state clearly instead of hanging on QR generation.
- `phoned` falls back to a `0600` keyfile (`~/.config/phonebridge/device_identity.key`) when `org.freedesktop.secrets` Secret Service is unavailable.
- Debian package `postinst` enables `phoned.service` globally for user sessions (`systemctl --global enable phoned.service`).
- `scripts/install-release.sh` and bundled `install.sh` check remote `.sha256` digests and file contents before downloading or overwriting unchanged files.

## [0.1.1] - 2026-12-16

### Added
- Debian/Ubuntu `.deb` release packaging (`scripts/package-deb.sh`) built on `ubuntu-22.04` for broader glibc compatibility across Ubuntu 24.04+, Debian 13+, Fedora, Arch, and openSUSE.
- One-line release downloader and installer (`scripts/install-release.sh`) that fetches the latest desktop tarball from GitHub Releases, verifies its SHA-256 checksum, installs binaries/service/icons, and checks distro runtime packages.
- Expanded `README.md` download and installation guides for Ubuntu/Debian, Fedora, Arch, openSUSE, and other Linux distributions.

## [0.1.0] - 2026-12-15

### Added
- End-to-end encrypted device pairing via single-use 2-minute QR codes with Ed25519 (`iroh` QUIC) and X25519 (`Noise_IK_25519_AESGCM_SHA256`) keys.
- Offline Bluetooth RFCOMM transport fallback (`org.bluez.Profile1` with 4 KiB-chunked writes) when no IP route is available.
- Bidirectional notification mirroring, inline replies, actions, and dismissal synchronization, including HyperOS listener auto-rebind and delivery-gated deduplication.
- PipeWire telephony integration (`org.pipewire.Telephony`) for Bluetooth HFP calls, DTMF tones, call/media audio routing, synced contacts caller ID, and SMS threads/sending.
- Two-way Wayland text clipboard sync (`ext-data-control-v1` / `zwlr_data_control_manager_v1`) with password-manager hint filtering.
- Resumable, BLAKE3-verified bidirectional file transfers and Android Share Sheet target (*Send to PC*).
- FUSE3 phone filesystem mount (`~/PhoneBridge`), two-way SQLite + version-vector folder sync (`~/PhoneBridge-Sync`), and one-way camera backup (`~/Pictures/PhoneBridge-Camera`).
- Bidirectional MPRIS media playback controls and phone remote touchpad/keyboard input (`zwlr_virtual_pointer_v1`, `zwp_virtual_keyboard_v1`, `/dev/uinput` fallback).
- Allowlisted, shell-free remote command execution (`~/.config/phonebridge/commands.json`).
- GTK4 / libadwaita desktop GUI, `phonectl` CLI (including `phonectl doctor`), systemd user service (`phoned.service`), and desktop/Android release packaging scripts & CI/CD workflows.

### Removed
- Removed all Shizuku and wired/wireless ADB dependencies from the Android app and desktop daemon.

