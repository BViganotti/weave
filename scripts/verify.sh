#!/bin/sh
# Full local gate. No CI is used by this repository.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT"
exec make verify
