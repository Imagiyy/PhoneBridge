<p align="center">
  <img src="desktop/icons/hicolor/256x256/apps/phonebridge.png" alt="PhoneBridge icon" width="128">
</p>

# PhoneBridge

A private, end-to-end encrypted companion that links an Android phone to a Linux (Wayland) desktop.
No account and no cloud service: the two devices pair once with a QR code and then talk directly.

## Features

- **Notifications:** mirror phone notifications to the desktop, reply to and dismiss them.
- **Calls and SMS:** dial, answer and hang up through PipeWire telephony, send DTMF, read and send SMS, and caller ID from contacts.
- **Clipboard:** two-way text clipboard sync (Wayland `ext-data-control` / `wlr-data-control`).
- **Files:** resumable, BLAKE3-verified transfers in both directions, and the Android share sheet as a "Send to PC" target.
- **Phone filesystem:** mount the phone's PhoneBridge folder on the desktop over FUSE.
- **Folder sync and camera backup:** two-way folder sync with version vectors, and one-way camera backup.
- **Media:** MPRIS control in both directions, plus Phone/Laptop audio routing for media and calls.
- **Remote input:** use the phone as a touchpad and keyboard for the desktop.
- **Remote commands:** run desktop commands you allowlist yourself (`~/.config/phonebridge/commands.json`), with no shell involved.
- **Find my phone,** battery status, and `phonectl doctor` diagnostics.

## How it connects

| Transport | When | Security |
| --- | --- | --- |
| [iroh](https://iroh.computer) QUIC (direct, with relay fallback) | Normal case: same Wi-Fi, different networks, mobile data | Peer identity is the iroh Ed25519 endpoint ID |
| Bluetooth RFCOMM | Offline fallback when there is no network | `Noise_IK_25519_AESGCM_SHA256` with the X25519 keys exchanged during QR pairing |

Pairing uses a single-use token that expires after 2 minutes. Every paired device has its own capability
flags, and sensitive ones (clipboard, input, files, filesystem, calls, SMS, commands) are **off by default**.
Enable them per device from the desktop app.

## Repository layout

```
crates/core     protocol (protobuf), pairing, iroh + Noise links, transfers, sanitizing
crates/sync     folder sync engine (SQLite, version vectors, property tests)
crates/daemon   phoned: the desktop daemon (D-Bus, Wayland, PipeWire, FUSE, BlueZ)
crates/cli      phonectl: command-line client for phoned
crates/ffi      UniFFI bindings used by the Android app
android/        Android app (Kotlin, Jetpack Compose)
desktop/        GTK4 / libadwaita desktop app, desktop entry and icons
packaging/      systemd user service for phoned
proto/          phonebridge.proto wire protocol
spikes/         Phase 0 feasibility spikes and report
```

## Building

Requirements: Rust (edition 2024), and for Android the Android SDK, NDK, JDK 17+ and
[`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk).

### Desktop (Linux)

```sh
cargo test --workspace
./scripts/install-desktop.sh
```

The install script builds `phoned` and `phonectl` in release mode, installs them and the GUI into
`~/.local/bin`, installs the desktop entry and icons, and enables the `phoned` systemd user service.
The GUI needs GTK 4, libadwaita and PyGObject (`python3-gobject` on Fedora).

### Android

```sh
cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build --release -p phonebridge-ffi
cd android
./gradlew assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

On Xiaomi/HyperOS, `adb install` needs **Developer options → Install via USB** to be enabled.

## Pairing

1. Open PhoneBridge on the desktop and click **+ Pair new phone** (or run `phonectl pair`).
2. In the Android app, scan the QR code.
3. On the desktop, enable the capabilities you want for that phone under **Devices**.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
