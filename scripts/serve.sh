#!/bin/sh
# Launch the Studio. Configuration is documented in docs/studio.md.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"
exec cargo run --release -p weave-studio
