#!/bin/sh
# Full desktop gate, or format, Clippy and tests with --quick.
set -eu
exec "${PYTHON:-python3}" "$(dirname "$0")/verify.py" --jobs "${JOBS:-4}" "$@"
