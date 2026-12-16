<p align="center">
  <img src="desktop/icons/hicolor/scalable/apps/phonebridge.svg" alt="PhoneBridge icon" width="128">
</p>

<h1 align="center">PhoneBridge</h1>

<p align="center">
  <strong>Private, end-to-end encrypted companion linking Android and Linux (Wayland)</strong>
</p>

<p align="center">
  <a href="https://github.com/Imagiyy/PhoneBridge/actions/workflows/ci.yml"><img src="https://github.com/Imagiyy/PhoneBridge/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Imagiyy/PhoneBridge/releases"><img src="https://img.shields.io/github/v/release/Imagiyy/PhoneBridge?include_prereleases&label=release" alt="Release"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/Rust-2024-orange.svg" alt="Rust 2024">
  <img src="https://img.shields.io/badge/Android-10%2B%20(API%2029%2B)-3DDC84.svg" alt="Android 10+">
</p>

---

**PhoneBridge** connects your Android phone and Linux desktop directly without accounts, cloud servers, Shizuku, or ADB debugging. Pair once via a single-use QR code and communicate over encrypted peer-to-peer QUIC (`iroh`) or offline Bluetooth RFCOMM (`Noise_IK`).

## Contents

- [Features](#features)
- [How It Connects & Security Model](#how-it-connects--security-model)
- [Installation (Releases)](#installation-releases)
- [Quick Start & Pairing](#quick-start--pairing)
- [CLI & Default Paths](#cli--default-paths)
- [Building from Source](#building-from-source)
- [Repository Layout](#repository-layout)
- [Troubleshooting](#troubleshooting)
- [Contributing & Security](#contributing--security)
- [License](#license)

## Features

- **Notifications:** Mirror Android notifications to `org.freedesktop.Notifications`, perform notification actions, send inline replies, and synchronize dismissals in both directions.
- **Calls & SMS:** Dial, answer, hang up, and send DTMF tones through PipeWire telephony (`org.pipewire.Telephony`), switch call and media audio between phone and laptop, read/send SMS, and look up caller ID from synced contacts.
- **Clipboard:** Two-way text clipboard synchronization over Wayland (`ext-data-control-v1` / `zwlr_data_control_manager_v1`), skipping password-manager-hinted entries (`x-kde-passwordManagerHint`).
- **File Transfers & Share Sheet:** Resumable, BLAKE3-verified transfers in both directions, plus Android share-sheet integration (*Send to PC*).
- **Phone Filesystem Mount:** Browse your phone's synced folder directly at `~/PhoneBridge` via FUSE3.
- **Two-Way Folder Sync & Camera Backup:** SQLite + version-vector two-way sync (`~/PhoneBridge-Sync`) and one-way camera backup (`~/Pictures/PhoneBridge-Camera`).
- **Media Control & Audio Routing:** Bidirectional MPRIS media control and Bluetooth A2DP / HFP audio target switching.
- **Remote Input:** Use your phone as a desktop touchpad (pointer move, scroll, 3-finger gestures) and keyboard via `zwlr_virtual_pointer_v1` / `zwp_virtual_keyboard_v1` (with `/dev/uinput` fallback).
- **Allowlisted Remote Commands:** Trigger desktop commands configured in `~/.config/phonebridge/commands.json` by ID — executed directly with `exec` (no shell interpretation).
- **Diagnostics & Find My Phone:** Ring/silence your phone, monitor battery/charging state, and inspect system integrations with `phonectl doctor`.

## How It Connects & Security Model

| Transport | When Used | Authentication & Encryption |
| --- | --- | --- |
| **[iroh](https://iroh.computer) QUIC** | Same Wi-Fi, hotspot, different networks, mobile data (direct P2P with relay fallback) | Peer identity pinned to iroh Ed25519 endpoint ID |
| **Bluetooth RFCOMM** | Offline fallback when no IP network is available | `Noise_IK_25519_AESGCM_SHA256` using X25519 static keys exchanged during QR pairing |

- **Zero accounts / zero ADB:** Pairing generates a single-use token valid for **120 seconds**. Keys are stored in the Linux Secret Service (`oo7`) and Android app-private storage.
- **Least-privilege capabilities:** Each paired device has independent capability flags:
  - **Enabled by default:** `ping`, `battery`, `notifications`, `media_control`, `find_phone`.
  - **Disabled by default:** `clipboard`, `remote_input`, `file_transfer`, `filesystem_mount`, `calls`, `sms`, `remote_commands`.
- **Safe remote commands:** Commands are looked up by allowlisted ID (`[a-zA-Z0-9_-]{1,64}`) from `~/.config/phonebridge/commands.json` and spawned without invoking a shell.

## Installation (Releases)

Prebuilt **Desktop (Linux `x86_64` `.deb` & `.tar.gz`)** and **Mobile (Android `arm64-v8a` `.apk`)** releases are published on the [GitHub Releases](https://github.com/Imagiyy/PhoneBridge/releases/latest) page.

> **GUI compatibility note:** `phonebridge-gui` uses GTK 4 and `libadwaita` (`Adw.AlertDialog`, requiring `libadwaita >= 1.5` — included on Ubuntu 24.04+, Debian 13+, Fedora 40+, Arch, and openSUSE Tumbleweed). `phoned` and `phonectl` have no GTK requirement.

### Desktop: One-Line Pull & Install (Any Linux `x86_64` Distro)

Downloads the latest release tarball from GitHub, verifies its SHA-256 checksum, installs `phoned`, `phonectl`, and `phonebridge-gui` into `~/.local/bin`, registers desktop icons, and enables `phoned.service`. Re-running it checks the `.sha256` digest first and **skips downloading or replacing files that have not changed**:

```sh
curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash
```

To install a specific version instead of `latest`, or force a reinstall:

```sh
curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash -s -- v0.1.7
```

### Desktop: Ubuntu / Debian / Linux Mint / Pop!\_OS

**Option A — `.deb` package (recommended on Ubuntu 24.04+ / Debian 13+):**

Using `-z` with `curl` skips downloading the `.deb` if it is already present and unchanged on the server:

```sh
TAG=$(curl -fsSL https://api.github.com/repos/Imagiyy/PhoneBridge/releases/latest | sed -nE 's/.*"tag_name": *"([^"]+)".*/\1/p' | head -n1)
VER="${TAG#v}"
DEB="phonebridge_${VER}_amd64.deb"
curl -fL ${DEB:+-z "$DEB"} -o "$DEB" "https://github.com/Imagiyy/PhoneBridge/releases/download/${TAG}/${DEB}"
if [ "$(dpkg-query -W -f='${Version}' phonebridge 2>/dev/null || true)" != "$VER" ]; then
  sudo apt update
  sudo apt install -y "./${DEB}"
fi
systemctl --user enable --now phoned.service
```

**Option B — Tarball + `apt` runtime packages:**

```sh
sudo apt update
sudo apt install -y python3-gi python3-gi-cairo gir1.2-gtk-4.0 gir1.2-adw-1 fuse3 pipewire wireplumber bluez gnome-keyring
curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash
```

<details>
<summary>Ubuntu / GNOME Wayland notes (clipboard &amp; remote input)</summary>

- **Clipboard sync:** Uses `ext-data-control-v1` (GNOME 47+ / Ubuntu 25.04+, KDE Plasma 6.3+, Hyprland/Sway) or `zwlr_data_control_manager_v1`. GNOME 46 (Ubuntu 24.04 default) does not expose a Wayland data-control protocol natively.
- **Remote input:** On GNOME/KDE (where `zwlr_virtual_pointer_v1` is absent), `phoned` falls back to `/dev/uinput`. Ensure your user can access `/dev/uinput` (for example via group `input` + a udev rule `KERNEL=="uinput", GROUP="input", MODE="0660"`).

</details>

### Desktop: Fedora / Nobara / Arch / openSUSE / Other Distros

1. **Install runtime packages for your distro:**

   - **Fedora / Nobara:**
     ```sh
     sudo dnf install -y gtk4 libadwaita python3-gobject fuse3 pipewire wireplumber bluez
     ```
   - **Arch Linux / CachyOS / EndeavourOS / Manjaro:**
     ```sh
     sudo pacman -S --needed gtk4 libadwaita python-gobject fuse3 pipewire wireplumber bluez
     ```
   - **openSUSE Tumbleweed / Leap:**
     ```sh
     sudo zypper install -y gtk4 libadwaita-1-0 python3-gobject fuse3 pipewire wireplumber bluez
     ```

2. **Pull and install the latest release:**
   ```sh
   curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash
   ```
   Or download `phonebridge-desktop-v*-linux-x86_64.tar.gz` manually from [Releases](https://github.com/Imagiyy/PhoneBridge/releases/latest), extract it, and run `./install.sh`.

   > Ensure `~/.local/bin` is on your `PATH` to run `phonectl` in a terminal. On Linux `aarch64` or other architectures, follow [Building from Source](#building-from-source).

   To uninstall later, run `systemctl --user disable --now phoned.service` and `./scripts/uninstall-desktop.sh` (or `./uninstall.sh` inside the extracted tarball, or `sudo apt remove phonebridge` if installed via `.deb`).

### Mobile (Android)

1. Requires **Android 10 (API 29) or newer** (`arm64-v8a`).
2. Download `PhoneBridge-v*-android-arm64-v8a.apk` directly from the [GitHub Releases](https://github.com/Imagiyy/PhoneBridge/releases/latest) page on your phone (or via `gh release download -R Imagiyy/PhoneBridge -p '*.apk'`) and install it.
3. Open **PhoneBridge** and grant permissions for the features you enable (Camera for QR pairing, Notifications, Contacts/SMS, Media/Photos, Bluetooth Nearby Devices).
4. **Xiaomi / HyperOS / MIUI users:**
   - Enable **Notification access** for *PhoneBridge Notifications* in Android Settings.
   - Enable **Autostart** and set **Battery saver** to *No restrictions* for PhoneBridge so the OS does not unbind the notification listener or stop the background service.
   - If sideloading over USB with `adb install`, enable **Developer options → Install via USB**.

## Quick Start & Pairing

1. Launch **PhoneBridge** from your desktop application menu (or ensure `phoned` is running via `systemctl --user status phoned`).
2. Click **+ Pair new phone** in the desktop app (or run `phonectl pair` in a terminal).
3. Open **PhoneBridge** on your Android phone and scan the QR code.
4. On the desktop under **Devices**, toggle on the capabilities you want to allow (`file_transfer`, `clipboard`, `filesystem_mount`, `calls`, `sms`, `remote_input`, `remote_commands`).

## CLI & Default Paths

`phonectl` talks to `phoned` over `$XDG_RUNTIME_DIR/phonebridge/phoned.sock` (pass `--json` to any subcommand for script-friendly output):

```sh
phonectl status                                 # Daemon status & local Endpoint ID
phonectl pair                                   # Display a 2-minute QR pairing code
phonectl devices                                # List paired phones, transport & battery
phonectl doctor                                 # Check PipeWire, BlueZ, Notifications & Wayland
phonectl capability <id> clipboard on           # Enable/disable a per-device capability
phonectl send ~/Pictures/photo.jpg              # Send a file to the active phone
phonectl mount                                  # Mount phone folder at ~/PhoneBridge
phonectl sync-now                               # Trigger two-way sync immediately
phonectl sms --refresh                          # Refresh SMS threads from the phone
```

### Default Filesystem & Config Locations

| Purpose | Default Path |
| --- | --- |
| Daemon state & config | `~/.config/phonebridge/` (`$XDG_CONFIG_HOME/phonebridge`) |
| Custom remote commands | `~/.config/phonebridge/commands.json` |
| IPC socket | `$XDG_RUNTIME_DIR/phonebridge/phoned.sock` |
| Received files | `~/Downloads/PhoneBridge` (`$XDG_DOWNLOAD_DIR/PhoneBridge`) |
| Phone FUSE mountpoint | `~/PhoneBridge` |
| Two-way synced folder | `~/PhoneBridge-Sync` |
| Camera backup | `~/Pictures/PhoneBridge-Camera` |

Example `~/.config/phonebridge/commands.json`:

```json
[
  {
    "id": "lock_screen",
    "label": "Lock screen",
    "program": "loginctl",
    "args": ["lock-session"]
  },
  {
    "id": "media_play_pause",
    "label": "Play / Pause media",
    "program": "playerctl",
    "args": ["play-pause"]
  }
]
```

## Building from Source

### Prerequisites

- **Rust toolchain** (edition `2024`, stable)
- **System build dependencies:** `fuse3` development headers (`fuse3-devel` / `libfuse3-dev`), `dbus-1` development headers, `pkg-config`, `protobuf-compiler` (or bundled `protox` builds automatically)
- **Android build tools** (only needed for Android): JDK 17+, Android SDK (API 35/36) & NDK, [`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk), and `aarch64-linux-android` Rust target (`rustup target add aarch64-linux-android`)

### Build & Install Desktop

```sh
cargo test --workspace
./scripts/install-desktop.sh
```

To generate a release tarball (`dist/phonebridge-desktop-v*-linux-*.tar.gz` + `.sha256`):

```sh
./scripts/package-desktop.sh
```

### Build Android APK

```sh
cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build --release -p phonebridge-ffi
./android/gradlew -p android assembleDebug
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

To build a release APK in `dist/` (uses `ANDROID_KEYSTORE_PATH` / `ANDROID_KEYSTORE_PASSWORD` / `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` when set, or falls back to the debug keystore for local sideloading):

```sh
./scripts/package-android.sh
```

If you change exported UniFFI signatures in `crates/ffi/src/lib.rs`, regenerate the Kotlin bindings:

```sh
cargo build -p phonebridge-ffi
cargo run -p phonebridge-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libphonebridge_ffi.so \
  --language kotlin --out-dir android/app/src/main/java
```

## Repository Layout

```text
.github/           CI/CD workflows (desktop + Android releases), issue & PR templates
android/           Android app (Kotlin, Jetpack Compose, Gradle 9.3.1 wrapper)
crates/
  core/            Protobuf wire protocol, pairing tokens, iroh + Noise_IK links, transfers
  sync/            Two-way folder sync engine (SQLite, version vectors, property tests)
  daemon/          phoned Linux daemon (D-Bus, Wayland, PipeWire, FUSE3, BlueZ RFCOMM)
  cli/             phonectl CLI client for phoned
  ffi/             UniFFI bindings shared with the Android app
desktop/           GTK4 / libadwaita GUI, .desktop entry, hicolor icons
packaging/         systemd user unit (phoned.service)
proto/             phonebridge.proto definitions
scripts/           Install, uninstall, and desktop/Android release packaging scripts
spikes/            Phase 0 technical feasibility prototypes and report
```

## Troubleshooting

Run `phonectl doctor` first — it checks daemon connectivity, PipeWire/WirePlumber, Bluetooth HFP, desktop notifications (`actions` / `inline-reply`), and Wayland clipboard/input protocols.

- **Notifications do not mirror on Xiaomi/HyperOS:** Open the PhoneBridge Android app and tap **Rebind** if the notification status shows unbound, and ensure **Autostart** is allowed in MIUI/HyperOS settings.
- **Calls fail to route audio to the laptop:** Make sure `pipewire` and `wireplumber` user services are running and `ofonod` is **not** running (`ofonod` conflicts with `org.pipewire.Telephony`).
- **Clipboard or Remote Input unavailable:** Your Wayland compositor must support `ext-data-control-v1` or `zwlr_data_control_manager_v1` for clipboard, and `zwlr_virtual_pointer_v1` / `zwp_virtual_keyboard_v1` (or user access to `/dev/uinput`) for input.
- **Mount fails at `~/PhoneBridge`:** Ensure `fuse3` (`fusermount3`) is installed and `/etc/fuse.conf` / user permissions allow FUSE mounts. Run `phonectl unmount` to clear a stale mount.

## Contributing & Security

- See [CONTRIBUTING.md](CONTRIBUTING.md) for development checks (`cargo fmt`, `cargo clippy`, `cargo test`) and PR guidelines.
- See [SECURITY.md](SECURITY.md) for security model details and reporting vulnerabilities.
- See [CHANGELOG.md](CHANGELOG.md) for release history.

## License

Dual-licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT), at your option.
