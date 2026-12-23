import { join } from "node:path";
import { defineConfig, devices } from "@playwright/test";

const results = process.env.E2E_RESULTS ?? "test-results";

// Started by tests/e2e/run.ts, which has the server and the databases running.
export default defineConfig({
  testDir: "specs",
  outputDir: join(results, "traces"),
  fullyParallel: true,
  workers: 4,
  timeout: 30_000,
  // A test that passes only sometimes is a failure to look into.
  retries: 0,
  forbidOnly: true,
  reporter: [["list"], ["html", { outputFolder: join(results, "html"), open: "never" }], ["json", { outputFile: join(results, "report.json") }]],
  // The set-up needs a server without users.
  projects: process.env.E2E_STANDIN
    ? [{ name: "standin", testMatch: "standin.spec.ts" }]
    : [
        { name: "setup", testMatch: "setup.spec.ts" },
        { name: "product", testIgnore: ["setup.spec.ts", "standin.spec.ts"], dependencies: ["setup"] },
      ],
  use: {
    ...devices["Desktop Chrome"],
    baseURL: process.env.E2E_URL,
    viewport: { width: 1440, height: 900 },
    timezoneId: "UTC",
    locale: "en-GB",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
});
