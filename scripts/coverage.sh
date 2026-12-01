#!/bin/sh
# Local coverage summary. Requires cargo-llvm-cov to be installed.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"
exec cargo llvm-cov --workspace --summary-only
