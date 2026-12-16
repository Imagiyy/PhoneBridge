#!/usr/bin/env bash
# Builds and installs the PhoneBridge desktop side for the current user:
#   phoned + phonectl + phonebridge-gui -> ~/.local/bin
#   desktop entry, app icons, and the phoned systemd user service.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bin_dir="${HOME}/.local/bin"
data_dir="${XDG_DATA_HOME:-${HOME}/.local/share}"
unit_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"

echo "==> Building release binaries"
cargo build --release --manifest-path "${repo}/Cargo.toml" -p phonebridge-daemon -p phonebridge-cli

echo "==> Installing binaries to ${bin_dir}"
install -d "${bin_dir}"
install -m 0755 "${repo}/target/release/phoned" "${bin_dir}/phoned"
install -m 0755 "${repo}/target/release/phonectl" "${bin_dir}/phonectl"
install -m 0755 "${repo}/desktop/phonebridge_gui.py" "${bin_dir}/phonebridge-gui"

echo "==> Installing desktop entry and icons"
install -d "${data_dir}/applications"
# Use an absolute Exec path: graphical launchers often do not have ~/.local/bin on PATH.
sed "s|^Exec=phonebridge-gui$|Exec=${bin_dir}/phonebridge-gui|" \
    "${repo}/desktop/phonebridge.desktop" > "${data_dir}/applications/phonebridge.desktop"
find "${data_dir}/icons/hicolor" -type f -name 'phonebridge.png' -delete 2>/dev/null || true
(cd "${repo}/desktop/icons" && find hicolor -type f) | while read -r icon; do
    install -D -m 0644 "${repo}/desktop/icons/${icon}" "${data_dir}/icons/${icon}"
done
gtk-update-icon-cache -q -t "${data_dir}/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "${data_dir}/applications" 2>/dev/null || true

echo "==> Installing phoned user service"
install -D -m 0644 "${repo}/packaging/phoned.service" "${unit_dir}/phoned.service"
systemctl --user daemon-reload
systemctl --user enable phoned.service >/dev/null
systemctl --user restart phoned.service

echo "Done. Launch \"PhoneBridge\" from your app launcher."
