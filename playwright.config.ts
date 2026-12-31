import { defineConfig, devices } from "@playwright/test";

// The built interface and the real engine, joined by `mountli serve`. The tests start a server each, see tests/e2e/mountli.ts.
export default defineConfig({
  testDir: "tests/e2e",
  timeout: 20_000,
  expect: { timeout: 5_000 },
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: { trace: "retain-on-failure" },
  projects: [
    { name: "computer", use: { ...devices["Desktop Chrome"], viewport: { width: 1100, height: 720 } } },
    { name: "phone", use: { ...devices["Pixel 7"] } },
  ],
});
