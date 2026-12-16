#!/usr/bin/env bash
# Builds a Debian/Ubuntu .deb package in dist/ for x86_64 (amd64).
# Usage: ./scripts/package-deb.sh [version]
# Set SKIP_BUILD=1 to reuse existing target/release/{phoned,phonectl}.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
version="${1:-$(sed -nE 's/^version = "(.*)"/\1/p' "${repo}/Cargo.toml" | head -n1)}"
version="${version#v}"

arch="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
pkg_name="phonebridge_${version}_${arch}"
dist_dir="${repo}/dist"
stage_dir="${dist_dir}/deb-${pkg_name}"

if ! command -v dpkg-deb >/dev/null 2>&1; then
    echo "error: dpkg-deb is required to build a .deb package." >&2
    exit 1
fi

if [[ "${SKIP_BUILD:-0}" != "1" ]] || [[ ! -x "${repo}/target/release/phoned" ]] || [[ ! -x "${repo}/target/release/phonectl" ]]; then
    echo "==> Building release binaries for ${pkg_name}"
    cargo build --release --manifest-path "${repo}/Cargo.toml" -p phonebridge-daemon -p phonebridge-cli
fi

rm -rf "${stage_dir}"
mkdir -p \
    "${stage_dir}/DEBIAN" \
    "${stage_dir}/usr/bin" \
    "${stage_dir}/usr/share/applications" \
    "${stage_dir}/usr/share/icons" \
    "${stage_dir}/usr/lib/systemd/user" \
    "${stage_dir}/usr/share/doc/phonebridge"

install -m 0755 "${repo}/target/release/phoned" "${stage_dir}/usr/bin/phoned"
install -m 0755 "${repo}/target/release/phonectl" "${stage_dir}/usr/bin/phonectl"
install -m 0755 "${repo}/desktop/phonebridge_gui.py" "${stage_dir}/usr/bin/phonebridge-gui"

sed "s|^Exec=phonebridge-gui$|Exec=/usr/bin/phonebridge-gui|" \
    "${repo}/desktop/phonebridge.desktop" > "${stage_dir}/usr/share/applications/phonebridge.desktop"
chmod 0644 "${stage_dir}/usr/share/applications/phonebridge.desktop"

cp -a "${repo}/desktop/icons/hicolor" "${stage_dir}/usr/share/icons/hicolor"

sed "s|^ExecStart=%h/.local/bin/phoned$|ExecStart=/usr/bin/phoned|" \
    "${repo}/packaging/phoned.service" > "${stage_dir}/usr/lib/systemd/user/phoned.service"
chmod 0644 "${stage_dir}/usr/lib/systemd/user/phoned.service"

install -m 0644 "${repo}/README.md" "${stage_dir}/usr/share/doc/phonebridge/README.md"
install -m 0644 "${repo}/CHANGELOG.md" "${stage_dir}/usr/share/doc/phonebridge/CHANGELOG.md"
cat "${repo}/LICENSE-MIT" "${repo}/LICENSE-APACHE" > "${stage_dir}/usr/share/doc/phonebridge/copyright"
chmod 0644 "${stage_dir}/usr/share/doc/phonebridge/copyright"

installed_kb="$(du -sk "${stage_dir}/usr" | cut -f1)"

cat > "${stage_dir}/DEBIAN/control" <<EOF
Package: phonebridge
Version: ${version}
Section: utils
Priority: optional
Architecture: ${arch}
Installed-Size: ${installed_kb}
Maintainer: Abrar <zuwiabrar@gmail.com>
Homepage: https://github.com/Imagiyy/PhoneBridge
Depends: python3, python3-gi, python3-gi-cairo, gir1.2-gtk-4.0, gir1.2-adw-1, libadwaita-1-0 (>= 1.5), fuse3, pipewire, wireplumber, bluez
Recommends: gnome-keyring | kwalletmanager, libnotify-bin
Description: Private, end-to-end encrypted Android and Linux companion
 PhoneBridge links an Android phone and a Linux (Wayland) desktop directly
 over iroh QUIC or offline Bluetooth RFCOMM (Noise_IK) without cloud
 accounts, Shizuku, or ADB debugging.
EOF

cat > "${stage_dir}/DEBIAN/postinst" <<'EOF'
#!/usr/bin/env bash
set -e
gtk-update-icon-cache -q -t /usr/share/icons/hicolor 2>/dev/null || true
update-desktop-database -q /usr/share/applications 2>/dev/null || true
if command -v systemctl >/dev/null 2>&1; then
    systemctl --global enable phoned.service >/dev/null 2>&1 || true
fi
echo "PhoneBridge installed. Launch \"PhoneBridge\" from your app menu or run:"
echo "  systemctl --user enable --now phoned.service"
EOF
chmod 0755 "${stage_dir}/DEBIAN/postinst"

cat > "${stage_dir}/DEBIAN/postrm" <<'EOF'
#!/usr/bin/env bash
set -e
gtk-update-icon-cache -q -t /usr/share/icons/hicolor 2>/dev/null || true
update-desktop-database -q /usr/share/applications 2>/dev/null || true
EOF
chmod 0755 "${stage_dir}/DEBIAN/postrm"

mkdir -p "${dist_dir}"
dpkg-deb --build --root-owner-group "${stage_dir}" "${dist_dir}/${pkg_name}.deb"
(cd "${dist_dir}" && sha256sum "${pkg_name}.deb" > "${pkg_name}.deb.sha256")
rm -rf "${stage_dir}"

echo "==> Created ${dist_dir}/${pkg_name}.deb"
cat "${dist_dir}/${pkg_name}.deb.sha256"

