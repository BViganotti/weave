// End-to-end Studio scenario. Run with `npx playwright test` or
// `tests/browser/run.sh`. The config starts the Rust server on port 8799.

let test;
let expect;
try {
  ({ test, expect } = require("@playwright/test"));
} catch (_) {
  ({ test, expect } = require("playwright/test"));
}

const TOKEN = "playwright-token-0123456789abcdef";
const LAUNCH = `/?token=${TOKEN}`;

test("the Weave workbench demonstrates incremental recomputation", async ({ page }) => {
  const errors = [];
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("pageerror", (error) => errors.push(String(error)));

  await page.goto(LAUNCH);
  await expect(page.locator("#dashboard-title")).toHaveText("Margin spreadsheet");
  await expect(page.locator(".engine-pill")).toContainText("live");

  const grand = page.locator(".cell", { has: page.locator(".cell-label", { hasText: /^Grand$/ }) });
  const grandValue = grand.locator(".cell-value");
  await expect(grandValue).toHaveText("43");

  // Edit an input through the real UI, not the API.
  const a1 = page.locator('input[aria-label="Edit A1"]');
  await a1.fill("20");
  await a1.press("Enter");
  await expect(grandValue).toHaveText("51", { timeout: 10000 });
  await expect(page.locator("#last-trace")).not.toHaveText("—");
  await expect(page.locator("#change-count")).toHaveText("10");
  await expect(page.locator("#recomputed-count")).not.toHaveText("0");

  // The unaffected row remains at its old value.
  const row2 = page.locator(".cell", { has: page.locator(".cell-label", { hasText: /^Row 2$/ }) });
  await expect(row2.locator(".cell-value")).toHaveText("13");

  // Return to a previously cached key: some nodes must be served from cache.
  await a1.fill("12");
  await a1.press("Enter");
  await expect(grandValue).toHaveText("43", { timeout: 10000 });
  await expect(page.locator(".cell.cached").first()).toBeVisible();

  // Graph view exposes observed and latent edges and the affected closure.
  await page.getByRole("button", { name: "Graph", exact: true }).click();
  await expect(page.locator("#view-graph")).toBeVisible();
  await expect(page.locator("#graph-nodes .node")).toHaveCount(27);
  await expect(page.locator("#graph-edges .edge.latent")).toHaveCount(2);
  await expect(page.locator("#graph-nodes .node.affected").first()).toBeVisible();

  const grandNode = page.locator("#graph-nodes .node", {
    has: page.locator('.node-title:text-is("Grand")'),
  });
  await grandNode.click();
  await expect(page.locator("#inspector-title")).toHaveText("Grand");
  await expect(page.locator("#inspector-body")).toContainText("Observed deps (2)");

  // Fit is deterministic and leaves all nodes in the SVG.
  await page.getByRole("button", { name: "Fit" }).click();
  await expect(page.locator("#graph-svg")).toHaveAttribute("viewBox", /^0 0 \d+ \d+$/);

  // Filtering dims unrelated nodes and reports the number of matches.
  const search = page.locator("#graph-search");
  await search.fill("Grand");
  await expect(page.locator("#graph-nodes .node.dim").first()).toBeVisible();
  await expect(page.locator("#graph-hint")).toContainText("1 match");
  await search.fill("");
  await expect(page.locator("#graph-nodes .node.dim")).toHaveCount(0);

  // Cache ledger shows checksummed entries and verifies cleanly.
  await page.getByRole("button", { name: "Cache", exact: true }).click();
  await expect(page.locator("#view-cache")).toBeVisible();
  await expect(page.locator("#cache-entries tr").first()).toBeVisible();
  await page.getByRole("button", { name: "Verify integrity" }).click();
  await expect(page.locator("#toast")).toContainText("0 corrupt");

  // Remove one entry and observe the bounded ledger shrink.
  const rows = page.locator("#cache-entries tr");
  const before = await rows.count();
  await rows.first().locator(".row-remove").click();
  await expect(page.locator("#toast")).toContainText("removed");
  await expect(rows).toHaveCount(before - 1);

  // Live queries are present and respond to input edits.
  await page.getByRole("button", { name: "Queries", exact: true }).click();
  await expect(page.locator(".query-card")).toHaveCount(3);
  await expect(page.locator(".query-name", { hasText: "Input sum" })).toBeVisible();

  // Audit rebuild is fully cache served and reports no value changes.
  await page.getByRole("button", { name: "Audit rebuild" }).click();
  await expect(page.locator("#toast")).toContainText("0 value changes");

  // The authenticated state snapshot can be downloaded.
  await page.getByRole("button", { name: "Timeline", exact: true }).click();
  const downloadPromise = page.waitForEvent("download");
  await page.locator("#download-state").click();
  const download = await downloadPromise;
  expect(download.suggestedFilename()).toBe("weave-state.json");

  // Switch scenarios and verify the dynamic status label.
  await page.locator("#scenario-select").selectOption("metrics");
  await expect(page.locator("#dashboard-title")).toHaveText("Service pulse", { timeout: 10000 });
  await page.getByRole("button", { name: "Dashboard", exact: true }).click();
  const status = page.locator(".cell", { has: page.locator(".cell-label", { hasText: /^Status$/ }) });
  await expect(status.locator(".cell-value")).toHaveText('"degraded"');
  await expect(page.locator("#scenario-select")).toHaveValue("metrics");

  // Help dialog is keyboard accessible.
  await page.getByRole("button", { name: "Help" }).click();
  await expect(page.locator("#help-dialog")).toHaveJSProperty("open", true);
  await page.keyboard.press("Escape");

  expect(errors, `console errors: ${errors.join("\n")}`).toEqual([]);
});
