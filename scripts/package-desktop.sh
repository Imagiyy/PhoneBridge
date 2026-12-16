#!/usr/bin/env bash
# Builds a self-contained Linux desktop release tarball in dist/.
# Usage: ./scripts/package-desktop.sh [version]
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
version="${1:-$(sed -nE 's/^version = "(.*)"/\1/p' "${repo}/Cargo.toml" | head -n1)}"
version="${version#v}"
arch="$(uname -m)"
pkg_name="phonebridge-desktop-v${version}-linux-${arch}"
dist_dir="${repo}/dist"
stage_dir="${dist_dir}/${pkg_name}"

echo "==> Building release binaries for ${pkg_name}"
cargo build --release --manifest-path "${repo}/Cargo.toml" -p phonebridge-daemon -p phonebridge-cli

rm -rf "${stage_dir}"
mkdir -p "${stage_dir}/bin" "${stage_dir}/desktop" "${stage_dir}/packaging"

install -m 0755 "${repo}/target/release/phoned" "${stage_dir}/bin/phoned"
install -m 0755 "${repo}/target/release/phonectl" "${stage_dir}/bin/phonectl"
install -m 0755 "${repo}/desktop/phonebridge_gui.py" "${stage_dir}/bin/phonebridge-gui"

install -m 0644 "${repo}/desktop/phonebridge.desktop" "${stage_dir}/desktop/phonebridge.desktop"
cp -a "${repo}/desktop/icons" "${stage_dir}/desktop/icons"
install -m 0644 "${repo}/packaging/phoned.service" "${stage_dir}/packaging/phoned.service"
install -m 0644 "${repo}/README.md" "${stage_dir}/README.md"
install -m 0644 "${repo}/LICENSE-MIT" "${stage_dir}/LICENSE-MIT"
install -m 0644 "${repo}/LICENSE-APACHE" "${stage_dir}/LICENSE-APACHE"
install -m 0755 "${repo}/scripts/uninstall-desktop.sh" "${stage_dir}/uninstall.sh"

cat > "${stage_dir}/install.sh" <<'EOF'
#!/usr/bin/env bash
# Installs prebuilt PhoneBridge desktop binaries, GUI, icons, and phoned user service,
# skipping files that are already identical.
set -euo pipefail

bundle="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bin_dir="${HOME}/.local/bin"
data_dir="${XDG_DATA_HOME:-${HOME}/.local/share}"
unit_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"

install_if_changed() {
    local mode="$1"
    local src="$2"
    local dst="$3"
    if [[ -e "${dst}" ]] && cmp -s "${src}" "${dst}"; then
        chmod "${mode}" "${dst}" 2>/dev/null || true
        return 1
    fi
    install -D -m "${mode}" "${src}" "${dst}"
    return 0
}

echo "==> Installing binaries to ${bin_dir}"
install -d "${bin_dir}"
daemon_changed=0
if install_if_changed 0755 "${bundle}/bin/phoned" "${bin_dir}/phoned"; then
    daemon_changed=1
fi
install_if_changed 0755 "${bundle}/bin/phonectl" "${bin_dir}/phonectl" || true
install_if_changed 0755 "${bundle}/bin/phonebridge-gui" "${bin_dir}/phonebridge-gui" || true

echo "==> Installing desktop entry and icons"
install -d "${data_dir}/applications"
tmp_desktop="$(mktemp)"
sed "s|^Exec=phonebridge-gui$|Exec=${bin_dir}/phonebridge-gui|" \
    "${bundle}/desktop/phonebridge.desktop" > "${tmp_desktop}"
desktop_changed=0
if install_if_changed 0644 "${tmp_desktop}" "${data_dir}/applications/phonebridge.desktop"; then
    desktop_changed=1
fi
rm -f "${tmp_desktop}"

icons_changed=0
if find "${data_dir}/icons/hicolor" -type f -name 'phonebridge.png' 2>/dev/null | grep -q .; then
    find "${data_dir}/icons/hicolor" -type f -name 'phonebridge.png' -delete 2>/dev/null || true
    icons_changed=1
fi
while IFS= read -r icon; do
    if install_if_changed 0644 "${bundle}/desktop/icons/${icon}" "${data_dir}/icons/${icon}"; then
        icons_changed=1
    fi
done < <(cd "${bundle}/desktop/icons" && find hicolor -type f)

if ((icons_changed == 1)); then
    gtk-update-icon-cache -q -t "${data_dir}/icons/hicolor" 2>/dev/null || true
fi
if ((desktop_changed == 1)); then
    update-desktop-database -q "${data_dir}/applications" 2>/dev/null || true
fi

echo "==> Installing phoned user service"
if install_if_changed 0644 "${bundle}/packaging/phoned.service" "${unit_dir}/phoned.service"; then
    daemon_changed=1
    systemctl --user daemon-reload
fi
systemctl --user enable phoned.service >/dev/null
if ((daemon_changed == 1)) || ! systemctl --user is-active --quiet phoned.service; then
    systemctl --user restart phoned.service
fi

echo "Done. Launch \"PhoneBridge\" from your app launcher (ensure ~/.local/bin is on PATH for phonectl)."
EOF
chmod 0755 "${stage_dir}/install.sh"

tar -C "${dist_dir}" -czf "${dist_dir}/${pkg_name}.tar.gz" "${pkg_name}"
(cd "${dist_dir}" && sha256sum "${pkg_name}.tar.gz" > "${pkg_name}.tar.gz.sha256")
rm -rf "${stage_dir}"

echo "==> Created ${dist_dir}/${pkg_name}.tar.gz"
cat "${dist_dir}/${pkg_name}.tar.gz.sha256"

