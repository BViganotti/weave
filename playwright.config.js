// Playwright configuration for the Studio browser scenario.
// The server is launched with a fixed token and an in-memory cache so the test
// is hermetic. No network access is required at runtime.

const token = "playwright-token-0123456789abcdef";

module.exports = {
  testDir: "./tests/browser",
  timeout: 90000,
  expect: { timeout: 10000 },
  workers: 1,
  reporter: "list",
  use: {
    baseURL: "http://127.0.0.1:8799",
    headless: true,
    viewport: { width: 1440, height: 1000 },
    trace: "retain-on-failure",
  },
  webServer: {
    command: "cargo run -q -p weave-studio",
    url: "http://127.0.0.1:8799/app.js",
    reuseExistingServer: false,
    timeout: 180000,
    env: {
      WEAVE_PORT: "8799",
      WEAVE_NO_OPEN: "1",
      WEAVE_MEMORY_CACHE: "1",
      WEAVE_TOKEN: token,
    },
  },
};
