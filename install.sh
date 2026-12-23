#!/usr/bin/env bash
# Install a verified release, or build from the local checkout / upstream source.
set -euo pipefail

repo="${YUBI_REPO:-temesgensida-code/yubi}"
install_dir="${YUBI_INSTALL_DIR:-${HOME}/.local/bin}"

case "$(uname -s)" in
    Linux*) os=linux ;;
    Darwin*) os=macos ;;
    MINGW*|MSYS*|CYGWIN*) os=windows ;;
    *) printf 'Unsupported operating system. Build with cargo install --path .\n' >&2; exit 1 ;;
esac
case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    i386|i686) arch=i686 ;;
    *) printf 'Unsupported architecture. Build with cargo install --path .\n' >&2; exit 1 ;;
esac
binary=yubi
if [[ "$os" == windows ]]; then binary=yubi.exe; fi
asset="yubi-${os}-${arch}"
if [[ "$os" == windows ]]; then asset="${asset}.exe"; fi

workspace="$(mktemp -d)"
staged=""
cleanup() {
    if [[ -n "$staged" ]]; then rm -f -- "$staged"; fi
    rm -rf -- "$workspace"
}
trap cleanup EXIT

fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 2 "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$2" "$1"
    else
        return 1
    fi
}

verify_checksum() {
    local expected actual
    read -r expected _ < "$2" || return 1
    [[ "$expected" =~ ^[[:xdigit:]]{64}$ ]] || return 1
    if command -v sha256sum >/dev/null 2>&1; then
        actual="$(sha256sum "$1")"
    elif command -v shasum >/dev/null 2>&1; then
        actual="$(shasum -a 256 "$1")"
    else
        return 1
    fi
    [[ "${actual%% *}" == "$expected" ]]
}

source_dir=""
if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
    source_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
fi
candidate=""
if [[ -n "$source_dir" && -f "$source_dir/Cargo.toml" ]] && command -v cargo >/dev/null 2>&1; then
    printf 'Building the local Yubi checkout...\n'
    cargo build --locked --release --manifest-path "$source_dir/Cargo.toml" --target-dir "$workspace/target"
    candidate="$workspace/target/release/$binary"
else
    base="https://github.com/$repo/releases/latest/download"
    printf 'Checking the latest verified Yubi release for %s/%s...\n' "$os" "$arch"
    if fetch "$base/$asset" "$workspace/$asset" && fetch "$base/$asset.sha256" "$workspace/$asset.sha256" && verify_checksum "$workspace/$asset" "$workspace/$asset.sha256"; then
        candidate="$workspace/$asset"
    else
        printf 'Verified release unavailable. Falling back to the locked Rust source build.\n'
        if ! command -v cargo >/dev/null 2>&1; then
            printf 'Install Rust 1.89+ from https://rustup.rs and retry.\n' >&2
            exit 1
        fi
        cargo install --locked --git "https://github.com/$repo.git" --root "$workspace/install" yubi
        candidate="$workspace/install/bin/$binary"
    fi
fi

# Check the candidate before touching a previously installed executable.
[[ -s "$candidate" ]] || { printf 'Build or download produced an empty binary.\n' >&2; exit 1; }
mkdir -p -- "$install_dir"
staged="$(mktemp "$install_dir/.yubi.XXXXXX")"
install -m 0755 "$candidate" "$staged"
mv -f -- "$staged" "$install_dir/$binary"
staged=""
printf 'Installed %s\n' "$install_dir/$binary"
case ":${PATH}:" in
    *":${install_dir}:"*) printf 'Run yubi to start practicing.\n' ;;
    *)
        printf 'Add the installation directory to your shell PATH, then run yubi.\n'
        case "$(basename "${SHELL:-bash}")" in
            fish) printf '  fish_add_path %q\n' "$install_dir" ;;
            *) printf '  export PATH=%q:\"$PATH\"\n' "$install_dir" ;;
        esac
        ;;
esac
