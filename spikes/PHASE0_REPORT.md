# Phase 0 Feasibility Spikes — Exit Report

- **Laptop:** Dell Vostro 3520, Fedora 44 (`7.3.6-200.fc44.x86_64`), Hyprland (`WAYLAND_DISPLAY=wayland-1`), PipeWire `1.6.11`, WirePlumber `0.5.19`, BlueZ `5.88` (`ofono` not installed)
- **Phone:** Xiaomi `2310FPCA4I` (`POCO C65`), Android `15` (SDK `35`), Shizuku `13.6.0.r1086.2650830c`

---

## Summary Scorecard

| Spike | Result | Key Measurement / Evidence | Design Changes / Notes for Later Phases |
| :--- | :--- | :--- | :--- |
| **0a** Calls (`busctl` + HFP audio) | **PASS** | Outgoing (`Dial`), incoming (`Call1.Answer`), and post-BT-reconnect two-way audio worked (`Codec=2` mSBC, `bluez_input`/`bluez_output` active, no BlueZ `Telephony1` hijack) | **Phase 5:** Load/configure PipeWire `module-echo-cancel` (`webrtc` AEC) + gain control to avoid acoustic echo on laptop speakers + mic. Discover gateways via `ObjectManager` on `/org/pipewire/Telephony` and calls via `ObjectManager` on `/org/pipewire/Telephony/agN` (`busctl --user tree` does not recurse into `/ag1`). |
| **0b** Shizuku background clipboard (text + image) | **PASS (with design change)** | `UserService` crashed on HyperOS (`LoadedApk.makeApplicationInner` NPE). `ShizukuBinderWrapper` + `IActivityManager`/`IContentProvider` succeeded while backgrounded: text (`textLen=50`) + image (`35096` bytes) | **Phase 3:** Do **not** use Shizuku `UserService` on HyperOS. Use in-process `ShizukuBinderWrapper` (`IClipboard` + `IActivityManager.getContentProviderExternal` / `IContentProvider.openAssetFile` as UID `2000`) with `HiddenApiBypass`, plus Share-target fallback when Shizuku is not running. Declare `rikka.shizuku.ShizukuProvider` explicitly in `AndroidManifest.xml`. |
| **0c** `iroh 1.7.0` LAN + mobile data | **PASS** | **LAN:** connected in `626.1ms` (`RELAY` ~`125ms` -> `DIRECT_IP` `10.2–16.3ms`). **Mobile data (`wlan0 DOWN`) <-> Wi-Fi:** connected in `1.269s` (`RELAY` `480–657ms` -> `DIRECT_IP` IPv6 `81.1–94.0ms`) | **Phase 1:** `netdev` calls `ndk_context::android_context()` (panicked and caught in raw CLI binary). Initialize `ndk_context::initialize_android_context(...)` in `crates/ffi` `JNI_OnLoad`. Keep relay fallback enabled for IPv4-only / symmetric CGNAT networks. |
| **0d** `scrcpy` app window | **PASS** | `scrcpy 5.0.1` (`--new-display -x --keep-active --start-app=com.android.settings`) with `SDL_APP_ID=android.com.android.settings`: VA-API decode, dynamic resize, native Wayland `class`/`initialClass` = `android.com.android.settings` (`xwayland: 0`) | **Phase 4:** `xdg_toplevel_icon_v1` is unsupported on compositor; `.desktop` files provide app icons. Hyprland window rules on `class:^(android\..*)` can optionally float/size portrait virtual displays. |
| **0e** RFCOMM 1 MiB both ways | **PASS (with design change)** | **Phone -> Laptop:** `1048576` B in `9.912s` (**`103.3 KiB/s`**). **Laptop -> Phone:** `1048576` B in `10.628s` (**`96.3 KiB/s`**), matching SHA-256 (`fbbab289f7f94b25`) | **Phase 7:** Unchunked 1 MiB `sendall()` on Linux BlueZ RFCOMM stalled in `sock_alloc_send_pskb`; chunking writes to `<= 4 KiB` eliminated stalls. `phoned`'s RFCOMM `Link` must cap write chunks (`<= 4 KiB`). |

---

## General Platform Findings

- **Xiaomi HyperOS USB installs:** `adb install` fails with `INSTALL_FAILED_USER_RESTRICTED` unless **Developer options -> Install via USB** is enabled (or APKs are installed via Files).
- **Android 15 edge-to-edge:** `targetSdk = 35` draws under status/navigation bars unless `WindowInsetsCompat.Type.systemBars()` padding or Compose insets are applied.
- **Toolchain verified:** `rustup` (`rustc 1.100.1`), `aarch64-linux-android`, `cargo-ndk 4.1.2`, Android NDK `30.0.16248370`, Gradle `8.14.3`, JDK `21.0.13`, `scrcpy 5.0.1`.
