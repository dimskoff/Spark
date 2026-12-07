#!/bin/sh
# The desktop gate. Every check lives in verify.py; this file only maps JOBS and arguments to it, so
# sh and PowerShell run the same steps. Full gate, or format, Clippy and tests with --quick.
set -eu
exec "${PYTHON:-python3}" "$(dirname "$0")/verify.py" --jobs "${JOBS:-4}" "$@"
