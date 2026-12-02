#!/bin/sh
# Spark CLI installer for Linux and macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/AcelateOrg/Spark/main/install.sh | sh
#
# Downloads spark from the latest GitHub release into ~/.local/bin (Windows: use install.ps1).
# Run it again (or `spark update`) to update. Options (environment variables):
#   SPARK_VERSION = v0.1.0          install this release instead of the latest
#   SPARK_BIN     = /usr/local/bin  install into this folder
#   SPARK_NO_PATH = 1               do not print PATH hints
#   SPARK_ARCHIVE = file.tar.gz     install from a local spark-<os>-<arch>.tar.gz (testing)
#   SPARK_REPO    = owner/repo      download from a fork (default AcelateOrg/Spark)
#   SPARK_ALLOW_UNVERIFIED = 1      install a release that has no .sha256 file (the checksum is verified otherwise)
#
# Installs `spark` and, when the archive has it, `spark-editor` (`spark editor`).
# Prebuilt: Linux x64, macOS arm64 (Apple Silicon). Anything else: build from source
#   git clone https://github.com/AcelateOrg/Spark.git && cd Spark && cargo build --release -p spark-cli
set -eu

repo="${SPARK_REPO:-AcelateOrg/Spark}"
bin="${SPARK_BIN:-$HOME/.local/bin}"

fail() {
    echo "spark install: $*" >&2
    exit 1
}

case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    *) fail "unsupported OS '$(uname -s)' (Windows: irm https://raw.githubusercontent.com/$repo/main/install.ps1 | iex)" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) arch=x64 ;;
    arm64 | aarch64) arch=arm64 ;;
    *) arch="$(uname -m)" ;;
esac
asset="spark-$os-$arch.tar.gz"
case "$asset" in
    spark-linux-x64.tar.gz | spark-macos-arm64.tar.gz) ;;
    *) fail "no prebuilt $asset (prebuilt: Linux x64, macOS arm64). Build from source:
  git clone https://github.com/$repo.git && cd Spark && cargo build --release -p spark-cli" ;;
esac

download() { # url file
    if command -v curl >/dev/null 2>&1; then
        curl -fSL --progress-bar -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        fail "needs curl or wget"
    fi
}

tmp="$(mktemp -d 2>/dev/null || mktemp -d -t spark-install)"
cleanup() {
    if [ -f "$tmp/staged" ]; then
        while IFS= read -r f; do rm -f "$f"; done <"$tmp/staged"
    fi
    rm -rf "$tmp"
    return 0
}
trap cleanup EXIT
trap 'exit 1' INT TERM

if [ -n "${SPARK_ARCHIVE:-}" ]; then
    cp "$SPARK_ARCHIVE" "$tmp/spark.tar.gz"
    tag=local
else
    if [ -n "${SPARK_VERSION:-}" ]; then
        tag="$SPARK_VERSION"
        url="https://github.com/$repo/releases/download/$tag/$asset"
    else
        tag=latest
        url="https://github.com/$repo/releases/latest/download/$asset"
    fi
    echo "Downloading Spark $tag ($asset) ..."
    download "$url" "$tmp/spark.tar.gz" || fail "download failed: $url (does release $tag have $asset?)"
    # The release publishes <asset>.sha256 next to every archive: refuse a corrupted or tampered download.
    if download "$url.sha256" "$tmp/spark.sha256" 2>/dev/null; then
        expected="$(cut -d' ' -f1 "$tmp/spark.sha256" | head -n 1 | tr 'A-F' 'a-f')"
        case "$expected" in
            *[!0-9a-f]* | "") fail "$asset.sha256 does not contain a SHA-256 checksum" ;;
        esac
        [ "${#expected}" -eq 64 ] || fail "$asset.sha256 does not contain a SHA-256 checksum"
        if command -v sha256sum >/dev/null 2>&1; then
            actual="$(sha256sum "$tmp/spark.tar.gz" | cut -d' ' -f1)"
        elif command -v shasum >/dev/null 2>&1; then
            actual="$(shasum -a 256 "$tmp/spark.tar.gz" | cut -d' ' -f1)"
        else
            # fail closed: no tool, no install (unless the user explicitly opted out of verification)
            [ -n "${SPARK_ALLOW_UNVERIFIED:-}" ] || fail "neither sha256sum nor shasum is installed, so the download cannot be verified (install coreutils / perl, or set SPARK_ALLOW_UNVERIFIED=1)"
            echo "spark install: warning: no sha256 tool, installing UNVERIFIED (SPARK_ALLOW_UNVERIFIED is set)" >&2
            actual="$expected"
        fi
        if [ "$actual" != "$expected" ]; then
            fail "checksum mismatch for $asset (expected $expected, got $actual)"
        fi
    elif [ -z "${SPARK_ALLOW_UNVERIFIED:-}" ]; then
        fail "release $tag has no $asset.sha256, so the download cannot be verified (older release? set SPARK_ALLOW_UNVERIFIED=1 to install anyway)"
    fi
fi

mkdir -p "$tmp/x" "$bin"
tar -xzf "$tmp/spark.tar.gz" -C "$tmp/x" || fail "$asset is not a valid .tar.gz"

# The pair is installed as one: both are copied next to the old ones and run (`--version`) before anything is replaced, and
# when a replacement fails the ones already done are put back. Each replacement is a rename: a running spark
# (`spark update`) keeps its old inode.
# stage_exe NAME [required]: copies NAME from the archive to a fresh file in $bin and prints its path.
stage_exe() {
    found="$(find "$tmp/x" -type f -name "$1" | head -n 1)"
    if [ -z "$found" ]; then
        [ "${2:-}" = required ] && fail "$asset does not contain $1"
        return 0
    fi
    [ -d "$bin/$1" ] && fail "$bin/$1 is a folder"
    # macOS: files downloaded by a browser are quarantined; curl doesn't do that, but a local archive might.
    if [ "$os" = macos ] && command -v xattr >/dev/null 2>&1; then
        xattr -d com.apple.quarantine "$found" 2>/dev/null || true
    fi
    # A fresh file with an unpredictable name made by mktemp (O_EXCL, mode 600) in the target folder, so the final
    # mv is a same-filesystem rename and nobody can pre-plant a symlink under a fixed "<name>.new" path.
    staged="$(mktemp "$bin/.$1.XXXXXX")" || fail "cannot create a temporary file in $bin"
    printf '%s\n' "$staged" >>"$tmp/staged"
    cp "$found" "$staged"
    chmod 755 "$staged"
    "$staged" --version >/dev/null 2>&1 || fail "the downloaded $1 does not run (--version failed); the installed version was left untouched"
}
# swap_exe NAME STAGED: keeps the old one as a hard copy in $tmp for the way back.
swap_exe() {
    if [ -e "$bin/$1" ]; then
        cp -p "$bin/$1" "$tmp/old-$1" || return 1
    fi
    mv -f "$2" "$bin/$1"
}
# undo_exe NAME
undo_exe() {
    if [ -e "$tmp/old-$1" ]; then
        back="$(mktemp "$bin/.$1.XXXXXX")" && cp -p "$tmp/old-$1" "$back" && mv -f "$back" "$bin/$1"
    else
        rm -f "$bin/$1"
    fi
}
staged=
stage_exe spark required
new_spark="$staged"
staged=
stage_exe spark-editor
new_editor="$staged"
swap_exe spark "$new_spark" || { undo_exe spark; fail "cannot replace $bin/spark; the previous version was kept"; }
if [ -n "$new_editor" ]; then
    swap_exe spark-editor "$new_editor" || {
        undo_exe spark
        [ -e "$tmp/old-spark-editor" ] && undo_exe spark-editor
        fail "cannot replace $bin/spark-editor; the previous version of both was kept"
    }
fi

if [ -z "${SPARK_NO_PATH:-}" ]; then
    case ":$PATH:" in
        *":$bin:"*) ;;
        *)
            echo "Add $bin to your PATH, e.g.:"
            echo "  echo 'export PATH=\"$bin:\$PATH\"' >> ~/.profile   (zsh: ~/.zshrc)"
            ;;
    esac
fi

"$bin/spark" --version
echo "Spark $tag installed to $bin/spark"
[ -x "$bin/spark-editor" ] && echo "Editor: spark editor"
echo "Next:  spark new mygame   then   spark mygame"
