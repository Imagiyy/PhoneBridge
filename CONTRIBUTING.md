# Contributing to PhoneBridge

Thank you for helping improve PhoneBridge!

## Development Setup

### Desktop / Rust Workspace

Install system build dependencies:
- Rust (edition `2024`, stable)
- `pkg-config`, `libfuse3-dev` / `fuse3-devel`, `libdbus-1-dev` / `dbus-devel`
- Optional for GUI checks: Python 3, GTK 4, libadwaita, PyGObject

Run formatting, lints, and tests before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 -m py_compile desktop/phonebridge_gui.py
```

### Android & UniFFI

Install JDK 17+, Android SDK/NDK, `cargo-ndk`, and the Android Rust target:

```sh
rustup target add aarch64-linux-android
cargo install cargo-ndk
```

Build the native library and debug APK:

```sh
cargo ndk -t arm64-v8a -o android/app/src/main/jniLibs build --release -p phonebridge-ffi
./android/gradlew -p android assembleDebug
```

If you modify UniFFI exports in `crates/ffi/src/lib.rs`, regenerate the Kotlin bindings in `android/app/src/main/java/`:

```sh
cargo build -p phonebridge-ffi
cargo run -p phonebridge-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libphonebridge_ffi.so \
  --language kotlin --out-dir android/app/src/main/java
```

## Pull Request Guidelines

- Keep pull requests focused and include tests for new protocol, sync, or daemon logic.
- Update `CHANGELOG.md` under an `Unreleased` heading when adding user-facing features or fixes.
- Ensure CI checks pass (`cargo fmt`, `cargo clippy`, `cargo test`, Python syntax check, and Android build).
- Do not commit generated `.so` files in `jniLibs/`, signing keystores, or build artifacts (`target/`, `dist/`).

