#!/bin/sh
# Run the Playwright scenario using an already-installed Playwright.
# The Rust server is started by playwright.config.js; no network is needed.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$ROOT"
PW_VERSION=$(npx --no-install playwright --version 2>/dev/null | awk '{print $2}')
NODE_MODULES=""
for candidate in "$ROOT"/node_modules "$HOME"/.npm/_npx/*/node_modules; do
  if [ -d "$candidate/playwright" ]; then
    version=$(node -p "require('$candidate/playwright/package.json').version" 2>/dev/null || true)
    if [ "$version" = "$PW_VERSION" ]; then
      NODE_MODULES="$candidate"
      break
    fi
  fi
done
if [ -z "$NODE_MODULES" ]; then
  echo "Playwright $PW_VERSION is not installed. Install it with: npm install --no-save playwright" >&2
  exit 2
fi
export NODE_PATH="$NODE_MODULES${NODE_PATH:+:$NODE_PATH}"
exec npx --no-install playwright test --config "$ROOT/playwright.config.js" "$@"
