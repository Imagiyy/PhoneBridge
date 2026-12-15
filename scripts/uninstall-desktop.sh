#!/usr/bin/env bash
# Uninstalls the PhoneBridge desktop binaries, desktop entry, icons, and systemd user service.
set -euo pipefail

bin_dir="${HOME}/.local/bin"
data_dir="${XDG_DATA_HOME:-${HOME}/.local/share}"
unit_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"

echo "==> Stopping and disabling phoned user service"
if command -v systemctl >/dev/null 2>&1; then
    systemctl --user disable --now phoned.service 2>/dev/null || true
    rm -f "${unit_dir}/phoned.service"
    systemctl --user daemon-reload 2>/dev/null || true
else
    rm -f "${unit_dir}/phoned.service"
fi

echo "==> Removing binaries from ${bin_dir}"
rm -f "${bin_dir}/phoned" "${bin_dir}/phonectl" "${bin_dir}/phonebridge-gui"

echo "==> Removing desktop entry and icons"
rm -f "${data_dir}/applications/phonebridge.desktop"
find "${data_dir}/icons/hicolor" -type f -name 'phonebridge.*' -delete 2>/dev/null || true

gtk-update-icon-cache -q -t "${data_dir}/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "${data_dir}/applications" 2>/dev/null || true

echo "Done. User configuration in ~/.config/phonebridge and ~/PhoneBridge* was left intact."

