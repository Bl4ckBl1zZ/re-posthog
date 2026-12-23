import { join } from "node:path";
import { availableParallelism } from "node:os";
import { defineConfig, devices } from "@playwright/test";
import { LONG, times } from "./times.ts";

const long = Object.keys(times).filter((title) => times[title] >= LONG).map((title) => title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
const isLong = new RegExp(`(${long.join("|")})$`);
const product = { testIgnore: ["setup.spec.ts", "standin.spec.ts"], dependencies: ["setup"] };

const results = process.env.E2E_RESULTS ?? "test-results";

// Started by tests/e2e/run.ts, which has the server and the databases running.
export default defineConfig({
  testDir: "specs",
  outputDir: join(results, "traces"),
  fullyParallel: true,
  // They wait more than they work.
  workers: Number(process.env.E2E_WORKERS) || Math.min(8, Math.ceil(availableParallelism() * 1.5)),
  timeout: 30_000,
  // A test that passes only sometimes is a failure to look into.
  retries: 0,
  forbidOnly: true,
  reporter: [["list"], ["./times.ts"], ["html", { outputFolder: join(results, "html"), open: "never" }], ["json", { outputFile: join(results, "report.json") }]],
  // The set-up needs a server without users.
  projects: process.env.E2E_STANDIN
    ? [{ name: "standin", testMatch: "standin.spec.ts" }]
    : [
        { name: "setup", testMatch: "setup.spec.ts" },
        // In this order.
        { name: "long", grep: isLong, ...product },
        { name: "product", grepInvert: isLong, ...product },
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
