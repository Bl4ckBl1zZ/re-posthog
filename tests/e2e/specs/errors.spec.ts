// Error tracking with the tools that people use: posthog-js, posthog-cli and the plugins of
// the bundlers, and the pages that show the result.
import { execFile } from "node:child_process";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import posthogRollup from "@posthog/rollup-plugin";
import { PosthogWebpackPlugin } from "@posthog/webpack-plugin";
import type { Page } from "@playwright/test";
import { rollup } from "rollup";
import webpack from "webpack";
import { expect, test as base, type Data } from "../fixtures.ts";

const modules = new URL("../node_modules/", import.meta.url).pathname;
const run = promisify(execFile);

interface Shop {
  /** A small app with its own folder, which is removed at the end. */
  app: string;
  /** Opens the app in the page, with posthog-js in it. */
  visit: (page: Page) => Promise<void>;
}

const test = base.extend<Shop>({
  // eslint-disable-next-line no-empty-pattern
  app: async ({}, use) => {
    const app = mkdtempSync(join(tmpdir(), "errors-"));
    mkdirSync(join(app, "src"));
    writeFileSync(join(app, "src/cart.js"), `export function checkOut(cart) {
  const total = cart.items.length
  // The line that breaks.
  return cart.customer.name + total
}
`);
    // Two callers: the function of one is put into it, and then the map of webpack leaves out its file.
    writeFileSync(join(app, "src/main.js"), `import { checkOut } from './cart.js'
document.querySelector('#buy').addEventListener('click', () => checkOut({ items: [] }))
document.querySelector('#buy').addEventListener('blur', () => checkOut({ items: [], customer: {} }))
`);
    await use(app);
    rmSync(app, { recursive: true });
  },

  // A server of its own: browsers do not let a page from elsewhere talk to this machine.
  visit: async ({ data, app }, use) => {
    // Without the filter, headless browsers count as bots and nothing is sent.
    const config = JSON.stringify({ api_host: data.api.url, opt_out_useragent_filter: true, capture_exceptions: true, disable_compression: true });
    const html = `<!doctype html><title>Shop</title><button id="buy">Buy</button>
      <script type="module">import posthog from "/posthog.js"; window.posthog = posthog;
      posthog.init("${data.team.token}", {...${config}, loaded: () => { window.loaded = true }})</script>
      <script src="/main.js"></script>`;
    const files: Record<string, string> = { "/posthog.js": join(modules, "posthog-js/dist/module.js"), "/main.js": join(app, "dist/main.js") };
    const site = createServer((request, answer) => {
      const file = files[request.url ?? ""];
      if (request.url === "/") answer.writeHead(200, { "content-type": "text/html" }).end(html);
      else if (file && existsSync(file)) answer.writeHead(200, { "content-type": "application/javascript" }).end(readFileSync(file));
      else answer.writeHead(404).end();
    });
    await new Promise<void>((listening) => void site.listen(0, "127.0.0.1", listening));
    await use(async (page) => {
      await page.goto(`http://127.0.0.1:${(site.address() as AddressInfo).port}/`);
      await page.waitForFunction("window.loaded === true");
    });
    site.closeAllConnections();
    site.close();
  },
});

const settings = (data: Data) => ({
  personalApiKey: data.accounts.apiKey,
  projectId: String(data.team.id),
  host: data.api.url,
  sourcemaps: { releaseName: "shop", releaseVersion: "1.4.0", deleteAfterUpload: true },
});

function pack(app: string, plugins: unknown[], devtool: string | false) {
  return new Promise<void>((resolve, reject) => {
    const options = { mode: "production", context: app, entry: "./src/main.js", output: { path: join(app, "dist"), filename: "main.js" }, devtool, plugins };
    webpack(options as never, (error, stats) => (error || stats?.hasErrors() ? reject(error ?? new Error(stats?.toString())) : resolve()));
  });
}

const cli = (data: Data, home: string, ...args: string[]) =>
  run(join(modules, ".bin/posthog-cli"), args, {
    env: {
      PATH: process.env.PATH, HOME: home,
      POSTHOG_CLI_HOST: data.api.url, POSTHOG_CLI_PROJECT_ID: String(data.team.id), POSTHOG_CLI_API_KEY: data.accounts.apiKey,
    },
  });

/** The stored exceptions, once there are as many. */
async function exceptions(data: Data, count: number) {
  await expect.poll(async () => (await data.api.events(data.team)).filter(({ event }) => event === "$exception").length, { timeout: 20_000 }).toBe(count);
  return (await data.api.events(data.team)).filter(({ event }) => event === "$exception");
}

const WAYS = {
  "posthog-cli": async (data: Data, app: string) => {
    await pack(app, [], "source-map");
    const release = ["--release-name", "shop", "--release-version", "1.4.0"];
    await cli(data, app, "sourcemap", "inject", "--directory", join(app, "dist"), ...release);
    await cli(data, app, "sourcemap", "upload", "--directory", join(app, "dist"), ...release);
    // Again, as after a build that failed later.
    await cli(data, app, "sourcemap", "upload", "--directory", join(app, "dist"), ...release);
  },
  // It makes the source maps itself.
  "the webpack plugin": (data: Data, app: string) => pack(app, [new PosthogWebpackPlugin(settings(data))], false),
  "the Rollup plugin": async (data: Data, app: string) => {
    const build = await rollup({ input: join(app, "src/main.js"), plugins: [posthogRollup(settings(data))] });
    await build.write({ dir: join(app, "dist"), format: "iife", sourcemap: "hidden", compact: true });
    await build.close();
  },
};

for (const [name, build] of Object.entries(WAYS)) {
  test(`an exception of an app built with ${name} shows its code`, async ({ page, data, app, visit, shot }) => {
    test.setTimeout(90_000);
    await build(data, app);
    if (name !== "posthog-cli") expect(readdirSync(join(app, "dist")).filter((file) => file.endsWith(".map"))).toEqual([]);
    await visit(page);
    await page.getByRole("button", { name: "Buy" }).click();
    const [event] = await exceptions(data, 1);
    const [exception] = event.properties.$exception_list as { type: string; stacktrace: { frames: Record<string, unknown>[] } }[];
    expect(exception.type).toBe("TypeError");
    const frame = exception.stacktrace.frames.at(-1);
    expect(frame).toMatchObject({ resolved: true, in_app: true, line: 4 });
    expect(frame?.source).toMatch(/src\/cart\.js$/);
    expect(event.properties.$exception_release).toMatchObject({ project: "shop", version: "1.4.0" });

    await page.goto(`/project/${data.team.id}/error_tracking`);
    await page.getByRole("link", { name: "TypeError" }).click();
    await expect(page.getByRole("region", { name: "Code around line 4" })).toContainText("return cart.customer.name + total");
    await page.goto(`/project/${data.team.id}/error_tracking/configuration?section=symbol_sets`);
    await expect(page.getByRole("cell", { name: "Valid", exact: true }).first()).toBeVisible();
    if (name === "posthog-cli") await shot("errors-source-maps");
    // The SDK names the release in its events, and the files do not.
    await page.goto(`/project/${data.team.id}/error_tracking/configuration?section=releases`);
    await expect(page.getByRole("row", { name: /^1\.4\.0 shop/ })).toBeVisible();
  });
}

test("a wrong key does not upload anything", async ({ data, app }) => {
  await pack(app, [], "source-map");
  data.accounts.apiKey = "phx_wrong";
  const upload = cli(data, app, "sourcemap", "process", "--directory", join(app, "dist"), "--release-name", "shop", "--release-version", "1");
  await expect(upload).rejects.toThrow(/401|authenti/i);
});

test("SDKs do not send what a rule suppresses", async ({ page, data, visit, shot }) => {
  test.setTimeout(60_000);
  await page.goto(`/project/${data.team.id}/error_tracking/configuration?section=suppression_rules`);
  await page.getByRole("button", { name: "Add rule" }).click();
  await shot("errors-new-rule");
  await data.sql(`INSERT INTO error_rules (team_id, kind, filters) VALUES (${data.team.id}, 'suppression',
    '{"type": "AND", "values": [{"type": "event", "key": "$exception_types", "operator": "exact", "value": ["ChunkLoadError"]}]}');`);
  await page.reload();
  await expect(page.getByText("ChunkLoadError")).toBeVisible();
  await page.waitForTimeout(2500);
  const shop = await page.context().newPage();
  const config = shop.waitForResponse(/\/array\/.*\/config/);
  await visit(shop);
  const { errorTracking } = await (await config).json();
  expect(errorTracking.suppressionRules).toHaveLength(1);
  const sent: string[] = [];
  shop.on("request", (request) => sent.push(request.postData() ?? ""));
  await shop.evaluate(() => {
    const posthog = (window as any).posthog;
    posthog.captureException(Object.assign(new Error("old tab"), { name: "ChunkLoadError" }));
    posthog.captureException(new RangeError("too far"));
  });
  const [event] = await exceptions(data, 1);
  expect(event.properties.$exception_types).toEqual(["RangeError"]);
  // The server would drop it too.
  expect(sent.join()).toContain("RangeError");
  expect(sent.join()).not.toContain("ChunkLoadError");
});

test("an issue is resolved and opens again", async ({ page, data, shot }) => {
  test.setTimeout(60_000);
  const exception = () => ({
    event: "$exception", distinct_id: "ann",
    properties: {
      $lib: "posthog-python", $lib_version: "7.40.0", $current_url: "https://shop.example.test/cart",
      $exception_list: [{
        type: "ValueError", value: "The cart is empty", mechanism: { type: "generic", handled: false },
        stacktrace: { type: "raw", frames: [{
          platform: "python", filename: "shop/cart.py", abs_path: "/app/shop/cart.py", function: "pay", module: "shop.cart",
          lineno: 12, pre_context: ["def pay(cart):"], context_line: "    raise ValueError('The cart is empty')", post_context: [], in_app: true,
        }] },
      }],
    },
  });
  await data.capture([exception(), exception()]);
  await page.goto(`/project/${data.team.id}/error_tracking`);
  await expect(page.getByRole("link", { name: "ValueError" })).toBeVisible();
  await shot("errors-list");
  await page.getByRole("link", { name: "ValueError" }).click();
  await expect(page.getByRole("region", { name: "Code around line 12" })).toBeVisible();
  await shot("errors-issue");
  await page.getByRole("button", { name: "Resolve" }).click();
  await expect(page.getByRole("button", { name: "Status: Resolved" })).toBeVisible();
  await data.capture([exception()]);
  await page.reload();
  await expect(page.getByRole("button", { name: "Status: Active" })).toBeVisible();
  const messages = await data.sql(`SELECT payload->>'event' FROM jobs
    WHERE kind = 'destinations.internal_event' AND payload->>'team_id' = '${data.team.id}' ORDER BY id;`);
  expect(messages.trim().split("\n")).toEqual(["$error_tracking_issue_created", "$error_tracking_issue_reopened"]);
});

test("the settings for spikes", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/error_tracking/configuration?section=spikes`);
  await page.getByRole("textbox", { name: "Minimum" }).fill("50");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Saved")).toBeVisible();
  await page.reload();
  await expect(page.getByRole("textbox", { name: "Minimum" })).toHaveValue("50");
  await shot("errors-spikes");
});
