#!/usr/bin/env bash
# Builds the Android FFI library and release APK in dist/.
# Uses ANDROID_KEYSTORE_PATH/PASSWORD/ALIAS env vars when set; otherwise signs
# the release APK with the local debug keystore so it can be sideloaded directly.
# Usage: ./scripts/package-android.sh [version]
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
version="${1:-$(sed -nE 's/^version = "(.*)"/\1/p' "${repo}/Cargo.toml" | head -n1)}"
version="${version#v}"
dist_dir="${repo}/dist"
out_name="PhoneBridge-v${version}-android-arm64-v8a.apk"

mkdir -p "${dist_dir}"

if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/javac" ]]; then
    if ! command -v javac >/dev/null 2>&1; then
        for candidate in "${HOME}"/.jdks/jdk-*; do
            if [[ -x "${candidate}/bin/javac" ]]; then
                export JAVA_HOME="${candidate}"
                echo "==> Using detected JDK at ${JAVA_HOME}"
                break
            fi
        done
    fi
fi

echo "==> Building phonebridge-ffi (arm64-v8a release)"
cargo ndk \
    --manifest-path "${repo}/Cargo.toml" \
    -t arm64-v8a \
    -o "${repo}/android/app/src/main/jniLibs" \
    build --release -p phonebridge-ffi

echo "==> Building Android release APK"
if [[ -z "${ANDROID_KEYSTORE_PATH:-}" ]]; then
    export PHONEBRIDGE_SIGN_DEBUG=1
    echo "    (ANDROID_KEYSTORE_PATH not set; signing release APK with debug keystore)"
fi

"${repo}/android/gradlew" -p "${repo}/android" assembleRelease

apk_src="${repo}/android/app/build/outputs/apk/release/app-release.apk"
if [[ ! -f "${apk_src}" ]]; then
    echo "error: expected signed APK at ${apk_src}" >&2
    exit 1
fi

install -m 0644 "${apk_src}" "${dist_dir}/${out_name}"
(cd "${dist_dir}" && sha256sum "${out_name}" > "${out_name}.sha256")

echo "==> Created ${dist_dir}/${out_name}"
cat "${dist_dir}/${out_name}.sha256"

