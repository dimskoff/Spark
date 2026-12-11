#!/bin/sh
# The desktop gate. Every check lives in verify.py; this file only maps JOBS and arguments to it, so
# sh and PowerShell run the same steps. Full gate, or format, Clippy and tests with --quick.
# --snapshot exports HEAD and runs the full gate there (the shared tree is not release evidence).
set -eu

for arg in "$@"; do
    case "$arg" in
        --quick|--snapshot) ;;
        *)
            echo "verify.sh: unexpected argument '$arg'" >&2
            echo "the gate takes --quick or --snapshot; parallel jobs come from JOBS=N" >&2
            exit 2
            ;;
    esac
done

# An unset JOBS means verify.py picks a memory-aware default (2 on a 16 GiB machine).
if [ -n "${JOBS:-}" ]; then
    set -- --jobs "$JOBS" "$@"
fi
exec "${PYTHON:-python3}" "$(dirname "$0")/verify.py" "$@"
