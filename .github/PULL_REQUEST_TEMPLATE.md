## Summary

<!-- Briefly describe what this PR changes and why. -->

## Type of Change

- [ ] Bug fix
- [ ] New feature
- [ ] Documentation / packaging / CI
- [ ] Refactor / cleanup

## Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes
- [ ] `cargo test --workspace` passes
- [ ] `python3 -m py_compile desktop/phonebridge_gui.py` passes (if desktop GUI changed)
- [ ] Android builds with `cargo ndk` + `./android/gradlew -p android assembleDebug` (if FFI or Android changed)
- [ ] Updated `CHANGELOG.md` and `README.md` if user-facing behavior changed

