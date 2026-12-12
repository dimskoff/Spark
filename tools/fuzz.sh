#!/bin/sh
# Coverage-guided fuzzing acceptance: every target for an hour (by default), one log each.
#
#   tools/fuzz.sh [--time SECONDS] [--target NAME]...
#
# Requires a nightly toolchain and `cargo install cargo-fuzz`. It does not run natively on Windows (see
# fuzz/README.md). The working tree must be clean: the logs are named after the commit they ran on.
set -eu

seconds=3600
targets="fbx gltf scene command pack net"

while [ $# -gt 0 ]; do
    case "$1" in
        --time)
            [ $# -ge 2 ] || { echo "--time needs a number of seconds" >&2; exit 2; }
            seconds=$2
            shift 2
            ;;
        --target)
            [ $# -ge 2 ] || { echo "--target needs a name" >&2; exit 2; }
            targets=$2
            shift 2
            ;;
        -h|--help)
            sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$root"

case "$(uname -s 2>/dev/null || echo unknown)" in
    MINGW*|MSYS*|CYGWIN*)
        echo "cargo-fuzz cannot link on Windows; run this on Linux or macOS (see fuzz/README.md)" >&2
        exit 2
        ;;
esac

case "$seconds" in
    ''|*[!0-9]*) echo "--time must be a positive number of seconds" >&2; exit 2 ;;
esac
[ "$seconds" -ge 60 ] || { echo "--time is in seconds; an acceptance run is 3600" >&2; exit 2; }

command -v cargo >/dev/null 2>&1 || { echo "cargo is not on PATH" >&2; exit 2; }
cargo +nightly --version >/dev/null 2>&1 || { echo "install a nightly toolchain: rustup toolchain install nightly" >&2; exit 2; }
cargo fuzz --version >/dev/null 2>&1 || { echo "install cargo-fuzz: cargo install cargo-fuzz --locked" >&2; exit 2; }

if [ -n "$(git status --porcelain)" ]; then
    echo "the working tree is dirty; commit first so the evidence names one revision" >&2
    git status --short >&2
    exit 2
fi

sha=$(git rev-parse HEAD)
# The harness is a separate workspace: the desktop lock check does not cover it.
cargo +nightly metadata --locked --format-version 1 --manifest-path fuzz/Cargo.toml >/dev/null || {
    echo "the harness lock is stale or unavailable; resolve it before recording evidence" >&2
    exit 2
}
evidence="$root/target/evidence/fuzz/$sha"
mkdir -p "$evidence"

export CARGO_INCREMENTAL=0
for target in $targets; do
    corpus="$root/fuzz/corpus/$target"
    seeds="$root/fuzz/seeds/$target"
    mkdir -p "$corpus"
    log="$evidence/$target.log"
    echo "== $target for ${seconds}s"
    # The first corpus directory receives new units; the seeds are read-only.
    args="$corpus"
    [ -d "$seeds" ] && args="$args $seeds"
    # shellcheck disable=SC2086
    if ! (cd "$root/fuzz" && exec cargo +nightly fuzz run "$target" $args -- \
        -max_total_time="$seconds" -rss_limit_mb=4096 -timeout=60 -print_final_stats=1) >"$log" 2>&1; then
        echo "FAILED: $target (see $log)" >&2
        tail -n 40 "$log" >&2
        exit 1
    fi
    if grep -qE 'SUMMARY: libFuzzer|ERROR: libFuzzer|deadly signal' "$log"; then
        echo "FAILED: $target reported a crash (see $log)" >&2
        tail -n 40 "$log" >&2
        exit 1
    fi
    grep -E '^Done [0-9]+ runs|stat::number_of_executed_units' "$log" | tail -n 2 || true
done

if [ "$(git rev-parse HEAD)" != "$sha" ] || [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo "tracked inputs changed during the run; these logs cannot certify $sha" >&2
    exit 1
fi

echo "fuzz: all targets ran ${seconds}s without a crash [$sha]"
echo "logs: $evidence"
