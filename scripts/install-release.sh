#!/usr/bin/env bash
# Pulls the latest (or specified) PhoneBridge desktop release from GitHub,
# verifies its SHA-256 checksum, and installs it for the current user.
# Skips downloading or reinstalling when files are already cached or unchanged.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash -s -- v0.1.2
#   FORCE=1 curl -fsSL https://raw.githubusercontent.com/Imagiyy/PhoneBridge/main/scripts/install-release.sh | bash
set -euo pipefail

repo_slug="Imagiyy/PhoneBridge"
force="${FORCE:-0}"
requested_tag=""

for arg in "$@"; do
    case "${arg}" in
        --force|-f)
            force=1
            ;;
        *)
            requested_tag="${arg}"
            ;;
    esac
done
requested_tag="${requested_tag:-${PHONEBRIDGE_VERSION:-}}"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "error: PhoneBridge desktop releases only support Linux." >&2
    exit 1
fi

arch="$(uname -m)"
if [[ "${arch}" != "x86_64" ]]; then
    echo "error: prebuilt desktop tarballs currently target x86_64 (found ${arch})." >&2
    echo "Build from source instead: https://github.com/${repo_slug}#building-from-source" >&2
    exit 1
fi

download_file() {
    local url="$1"
    local dest="$2"
    if command -v curl >/dev/null 2>&1; then
        if [[ -f "${dest}" ]]; then
            curl -fL --retry 3 --progress-bar -z "${dest}" -o "${dest}" "${url}"
        else
            curl -fL --retry 3 --progress-bar -o "${dest}" "${url}"
        fi
    elif command -v wget >/dev/null 2>&1; then
        wget -N -q --show-progress -O "${dest}" "${url}"
    else
        echo "error: either curl or wget is required." >&2
        exit 1
    fi
}

download_quiet() {
    local url="$1"
    local dest="$2"
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 3 -o "${dest}" "${url}"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "${dest}" "${url}"
    else
        echo "error: either curl or wget is required." >&2
        exit 1
    fi
}

resolve_latest_tag() {
    local final_url=""
    if command -v curl >/dev/null 2>&1; then
        final_url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${repo_slug}/releases/latest" || true)"
    elif command -v wget >/dev/null 2>&1; then
        final_url="$(wget --spider -S "https://github.com/${repo_slug}/releases/latest" 2>&1 | sed -nE 's/^  Location: (.*)$/\1/p' | tail -n1 | tr -d '\r' || true)"
    fi
    local tag="${final_url##*/}"
    if [[ -n "${tag}" && "${tag}" != "latest" ]]; then
        printf '%s\n' "${tag}"
        return 0
    fi
    if command -v curl >/dev/null 2>&1; then
        tag="$(curl -fsSL "https://api.github.com/repos/${repo_slug}/releases/latest" | sed -nE 's/.*"tag_name"[[:space:]]*:[[:space:]]*"([^"]+)".*/\1/p' | head -n1)"
        if [[ -n "${tag}" ]]; then
            printf '%s\n' "${tag}"
            return 0
        fi
    fi
    return 1
}

if [[ -n "${requested_tag}" ]]; then
    tag="v${requested_tag#v}"
else
    echo "==> Checking latest PhoneBridge release on GitHub"
    tag="$(resolve_latest_tag)" || {
        echo "error: could not determine latest release tag. Pass a tag explicitly, e.g. v0.1.2." >&2
        exit 1
    }
fi

tarball="phonebridge-desktop-${tag}-linux-${arch}.tar.gz"
base_url="https://github.com/${repo_slug}/releases/download/${tag}"

bin_dir="${HOME}/.local/bin"
data_dir="${XDG_DATA_HOME:-${HOME}/.local/share}/phonebridge"
cache_dir="${XDG_CACHE_HOME:-${HOME}/.cache}/phonebridge/${tag}"
stamp_file="${data_dir}/installed-release.sha256"
mkdir -p "${data_dir}" "${cache_dir}"

sha_file="${cache_dir}/${tarball}.sha256"
tar_file="${cache_dir}/${tarball}"

tmp_dir="$(mktemp -d)"
trap 'rm -rf "${tmp_dir}"' EXIT

download_quiet "${base_url}/${tarball}.sha256" "${sha_file}"

if [[ "${force}" != "1" ]] \
    && [[ -f "${stamp_file}" ]] \
    && cmp -s "${sha_file}" "${stamp_file}" \
    && [[ -x "${bin_dir}/phoned" && -x "${bin_dir}/phonectl" && -x "${bin_dir}/phonebridge-gui" ]]; then
    echo "==> PhoneBridge ${tag} is already installed and up to date (nothing to download)."
    exit 0
fi

if [[ -f "${tar_file}" ]] && command -v sha256sum >/dev/null 2>&1 && (cd "${cache_dir}" && sha256sum -c --status "${tarball}.sha256"); then
    echo "==> Using cached ${tarball} (${tag}, checksum verified)"
else
    echo "==> Downloading ${tarball} (${tag})"
    download_file "${base_url}/${tarball}" "${tar_file}"
    if command -v sha256sum >/dev/null 2>&1; then
        echo "==> Verifying SHA-256 checksum"
        (cd "${cache_dir}" && sha256sum -c "${tarball}.sha256")
    fi
fi

echo "==> Extracting and installing changed files"
tar -C "${tmp_dir}" -xzf "${tar_file}"
"${tmp_dir}/phonebridge-desktop-${tag}-linux-${arch}/install.sh"
cp -f "${sha_file}" "${stamp_file}"

# Check runtime dependencies and give distro-specific install hints if missing.
missing=()
if ! python3 -c 'import gi, cairo; gi.require_version("Gtk", "4.0"); gi.require_version("Adw", "1"); gi.require_foreign("cairo"); from gi.repository import Gtk, Adw' 2>/dev/null; then
    missing+=("GTK 4 / libadwaita / PyGObject")
fi
command -v fusermount3 >/dev/null 2>&1 || missing+=("fuse3")
command -v pipewire >/dev/null 2>&1 || missing+=("pipewire")
command -v bluetoothd >/dev/null 2>&1 || [[ -x /usr/libexec/bluetooth/bluetoothd || -x /usr/lib/bluetooth/bluetoothd ]] || missing+=("bluez")

if ((${#missing[@]} > 0)); then
    echo ""
    echo "Note: some optional or GUI runtime packages appear to be missing (${missing[*]})."
    distro_id=""
    distro_like=""
    if [[ -r /etc/os-release ]]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        distro_id="${ID:-}"
        distro_like="${ID_LIKE:-}"
    fi
    case " ${distro_id} ${distro_like} " in
        *" ubuntu "*|*" debian "*)
            echo "Install dependencies on Ubuntu/Debian:"
            echo "  sudo apt update && sudo apt install -y python3-gi python3-gi-cairo gir1.2-gtk-4.0 gir1.2-adw-1 fuse3 pipewire wireplumber bluez"
            ;;
        *" fedora "*|*" rhel "*)
            echo "Install dependencies on Fedora:"
            echo "  sudo dnf install -y gtk4 libadwaita python3-gobject fuse3 pipewire wireplumber bluez"
            ;;
        *" arch "*)
            echo "Install dependencies on Arch Linux:"
            echo "  sudo pacman -S --needed gtk4 libadwaita python-gobject fuse3 pipewire wireplumber bluez"
            ;;
        *" opensuse "*|*" suse "*)
            echo "Install dependencies on openSUSE:"
            echo "  sudo zypper install -y gtk4 libadwaita-1-0 python3-gobject fuse3 pipewire wireplumber bluez"
            ;;
    esac
fi

if [[ ":${PATH}:" != *":${HOME}/.local/bin:"* ]]; then
    echo ""
    echo "Add ~/.local/bin to your PATH to run phonectl from a terminal:"
    echo "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.bashrc"
fi
