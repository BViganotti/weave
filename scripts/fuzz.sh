#!/bin/sh
# Deterministic fuzzing. Extra arguments pass through to weave-fuzz.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"
exec cargo run --release -p weave-fuzz -- "$@"
