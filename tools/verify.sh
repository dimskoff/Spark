#!/bin/sh
# Local release gate: the same checks as .github/workflows/ci.yml, without GitHub Actions.
#   sh tools/verify.sh            full gate (format, clippy, tests, examples, golden, e2e)
#   sh tools/verify.sh --quick    format, clippy, tests only
#   JOBS=2 sh tools/verify.sh     fewer parallel rustc processes
set -u
cd "$(dirname "$0")/.."
export CARGO_INCREMENTAL=0
jobs="${JOBS:-4}"
quick=0
[ "${1:-}" = "--quick" ] && quick=1
failed=""

step() {
    name="$1"; shift
    echo "== $name"
    if "$@"; then echo "   ok"; else echo "   FAILED"; failed="$failed $name"; fi
}

step format cargo fmt --all --check
step clippy cargo clippy --locked --workspace --all-targets -j "$jobs" -- -D warnings
step tests cargo test --locked --workspace -j "$jobs"

if [ "$quick" -eq 0 ]; then
    step build cargo build --locked -p spark-cli -j "$jobs"
    spark="$(pwd)/target/debug/spark"
    examples() {
        bad=0
        for d in examples/[0-9]*/ examples/showcase/*/; do
            [ -f "$d/game.toml" ] || continue
            "$spark" check "$d" --frames 90 --json >/dev/null 2>&1 || { echo "   example failed: $d"; bad=1; }
        done
        for d in desktop-task-board cutscene physics-rigs strategy-navmesh; do
            [ -d "examples/$d" ] || continue
            "$spark" check "examples/$d" --frames 90 >/dev/null 2>&1 || { echo "   example failed: $d"; bad=1; continue; }
            if [ -d "examples/$d/tests" ]; then
                "$spark" test "examples/$d" >/dev/null 2>&1 || { echo "   scenario failed: $d"; bad=1; }
            fi
        done
        return $bad
    }
    golden() {
        bad=0
        for d in examples/[0-9]*/ examples/showcase/*/; do
            g="examples/_golden/$(basename "$d").png"
            [ -f "$g" ] || continue
            "$spark" golden "$d" --golden "$g" --frames 40 --size 480x270 --tolerance 0.05 --max-bad 0.15 >/dev/null 2>&1 \
                || { echo "   golden failed: $d"; bad=1; }
        done
        return $bad
    }
    step examples examples
    step golden golden
    step e2e sh tools/e2e/e2e.sh "$spark"
fi

if [ -n "$failed" ]; then echo "verify: FAILED:$failed"; exit 1; fi
echo "verify: ok"
