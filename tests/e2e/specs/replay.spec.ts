// The real posthog-js records a page on another origin. Then the product plays, finds, shares and deletes it.
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test } from "../fixtures.ts";

/** Milliseconds without use after which the SDK takes nobody to be there. Five minutes if nobody changes it. */
const IDLE = 6000;

/** A shop that loads the SDK from the product, as a script tag does. */
async function shop(api: string, token: string) {
  const config = JSON.stringify({ api_host: api, opt_out_useragent_filter: true, capture_pageleave: false, session_recording: { session_idle_threshold_ms: IDLE } });
  const html = `<!doctype html><html><head><title>Shop</title>
    <script src="${api}/static/array.js"></script>
    <script>posthog.init(${JSON.stringify(token)}, ${config})</script></head>
    <body style="margin:20px;font:20px sans-serif"><h1></h1><p id="said">Nothing yet</p>
      <input id="name" placeholder="Name"><input id="pin" type="password">
      <button id="go">Go</button><br><canvas id="chart" width="200" height="100"></canvas>
      <img src="https://outside.example/logo.png" alt="Logo">
      <script>
        document.querySelector("h1").textContent = location.pathname === "/second" ? "Second tab" : "First tab";
        let clicks = 0;
        document.getElementById("go").onclick = () => {
          document.getElementById("said").textContent = "Clicked " + ++clicks;
          const pen = document.getElementById("chart").getContext("2d");
          pen.fillStyle = "rgb(200, 30, 30)";
          pen.fillRect(0, 0, 200, 100);
          console.error("The basket is broken", clicks);
          fetch("/basket?clicks=" + clicks);
        };
      </script></body></html>`;
  const server = createServer((request, response) => {
    if (request.url?.startsWith("/basket")) response.writeHead(503).end("{}");
    else response.writeHead(200, { "content-type": "text/html" }).end(html);
  });
  // On localhost and 127.0.0.1 the SDK records no requests.
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.2", resolve));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.2:${port}`, close: () => (server.closeAllConnections(), server.close()) };
}

test("a visit is recorded, played, found, shared and deleted @slow", async ({ page, data, browser, baseURL, shot }) => {
  // Uploads wait up to 30 s for others, to share a file.
  test.setTimeout(150_000);
  const api = baseURL ?? "";
  const team = `/api/environments/${data.team.id}/`;
  const settings = {
    capture_console_log_opt_in: true,
    capture_performance_opt_in: true,
    session_replay_config: { record_canvas: true },
  };
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const changed = await page.request.patch(team, { headers, data: { session_recording_opt_in: true, settings } });
  expect(changed.status(), await changed.text()).toBe(200);
  await expect(async () => {
    const flags = await page.request.post("/flags/?v=2&config=true", { data: { token: data.team.token, distinct_id: "ann" } });
    expect((await flags.json()).sessionRecording).toMatchObject({ recordCanvas: true });
  }).toPass({ timeout: 20_000 });

  const site = await shop(api, data.team.token);
  const visitor = await browser.newContext({ viewport: { width: 1000, height: 700 } });
  await visitor.route("https://outside.example/**", (route) => route.fulfill({ status: 200, contentType: "image/svg+xml", body: "<svg xmlns='http://www.w3.org/2000/svg' width='30' height='30'/>" }));
  const first = await visitor.newPage();
  const now = () => first.evaluate(() => Date.now());
  await first.goto(site.url);
  await first.waitForFunction("window.posthog?.sessionRecordingStarted?.() === true");
  await first.waitForTimeout(1000);
  await first.fill("#name", "Ann Example");
  await first.fill("#pin", "31415926");
  await first.click("#go");
  // Three pictures of the canvas a second, and an upload every two.
  await first.waitForTimeout(3000);
  const session = (await first.evaluate("posthog.get_session_id()")) as string;

  const second = await visitor.newPage();
  await second.goto(`${site.url}/second`);
  await second.waitForFunction("window.posthog?.sessionRecordingStarted?.() === true");
  await second.waitForTimeout(1000);
  const inSecond = await second.evaluate(() => Date.now());
  await second.click("#go");
  await second.waitForTimeout(2500);
  expect(await second.evaluate("posthog.get_session_id()")).toBe(session);
  await second.close();

  await first.bringToFront();
  await first.waitForTimeout(2 * IDLE);
  await first.mouse.move(300, 300, { steps: 5 });
  await first.click("#go");
  await first.waitForTimeout(3000);
  const after = await now();
  await first.close();
  await visitor.close();
  site.close();

  await expect(async () => {
    const all = JSON.stringify(await data.api.recording(data.team, session));
    // Texts are compressed, so the newest event tells that all is there.
    expect(all).toContain('"plugin":"rrweb/console@1"');
    const times = (await data.api.recording(data.team, session)).map(({ timestamp }) => timestamp);
    expect(Math.max(...times)).toBeGreaterThan(after - 3500);
    // Nothing that was typed left the browser.
    expect(all).not.toContain("Ann Example");
    expect(all).not.toContain("31415926");
  }).toPass({ timeout: 60_000 });

  const outside: string[] = [];
  const watch = (one: typeof page) => one.context().route("https://outside.example/**", (route) => (outside.push(route.request().url()), route.fulfill({ status: 200, contentType: "image/svg+xml", body: "<svg xmlns='http://www.w3.org/2000/svg' width='30' height='30'/>" })));
  await watch(page);
  const policy: string[] = [];
  page.on("console", (message) => /content security policy/i.test(message.text()) && policy.push(message.text()));
  // All that the inspector can show, and no recording that follows by itself.
  const choices = { isDev: true, autoplay: null, console: ["info", "warn", "error"], network: ["fetch", "doc", "js", "css", "img", "other"] };
  await page.addInitScript((text) => localStorage.setItem("replay preferences", text), JSON.stringify(choices));
  const replay = `/project/${data.team.id}/replay`;
  const recorded = page.frameLocator('iframe[title="Recorded page"]');

  await test.step("play", async () => {
    // It plays by itself.
    await page.goto(`${replay}/${session}`);
    await expect(recorded.getByRole("heading", { name: "First tab" })).toBeVisible({ timeout: 15_000 });
    // It is there for a second only, so every frame is looked at.
    const seen = page.waitForFunction(
      () => document.querySelector<HTMLIFrameElement>('iframe[title="Recorded page"]')?.contentDocument?.querySelector("h1")?.textContent === "Second tab",
      undefined,
      { timeout: 20_000 },
    );
    await expect(recorded.getByText("Clicked 1")).toBeVisible({ timeout: 10_000 });
    await expect(recorded.locator("#name")).toHaveValue("***********");
    await expect(recorded.locator("#pin")).toHaveValue("********");
    // The picture of another server is shown, under the content policy that the server really sends.
    await expect.poll(() => recorded.getByAltText("Logo").evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(30);
    expect((await page.request.get(`${replay}/${session}`)).headers()["content-security-policy"]).toContain("img-src");
    expect(policy.filter((text) => text.includes("outside.example"))).toEqual([]);
    const canvas = recorded.locator("canvas > img");
    await expect(canvas).toBeVisible();
    expect(await canvas.evaluate((image: HTMLImageElement) => [image.offsetWidth, image.offsetHeight])).toEqual([200, 100]);
    // The other tab, and then the end without waiting through the pause.
    await seen;
    await page.getByLabel("Speed").selectOption("4");
    await expect(recorded.getByText("Clicked 2")).toBeVisible({ timeout: 20_000 });
    await expect(page.getByRole("button", { name: "Play again (space)" })).toBeVisible({ timeout: 15_000 });
    await shot("replay-real", { phone: false });

    await page.goto(`${replay}/${session}?at=${new Date(inSecond + 1000).toISOString()}`);
    await expect(recorded.getByRole("heading", { name: "Second tab" })).toBeVisible();
    await expect(recorded.getByText("Clicked 1")).toBeVisible();
    await page.getByRole("button", { name: /^(Pause|Play again) \(space\)$/ }).click();
  });

  await test.step("events, console and network", async () => {
    const inspector = page.getByRole("complementary", { name: "Dev mode" });
    const search = inspector.getByLabel("Search in what happened");
    await search.fill("$pageview");
    await expect(inspector.getByRole("button", { name: /Pageview/ }).first()).toBeVisible();
    await search.fill("BASKET is broken 2");
    const line = inspector.getByRole("button", { name: /The basket is broken 2/ });
    await expect(line).toHaveCount(1);
    await line.click();
    // It stands a second before the line, still in the other tab.
    await page.getByRole("button", { name: "Play (space)" }).click();
    await expect(recorded.getByRole("heading", { name: "First tab" })).toBeVisible();
    await search.fill("/basket?clicks=1");
    await expect(inspector.getByRole("button", { name: /503.*\/basket\?clicks=1/ }).first()).toBeVisible();
  });

  await test.step("find", async () => {
    const rows = page.getByRole("region", { name: "Recordings: rows" }).getByRole("listitem");
    await page.goto(`${replay}?console=basket+is+broken&min=0`);
    await expect(rows).toHaveCount(1);
    // The name opens it. The icons behind it, which come a moment later, set a filter.
    await rows.getByRole("button").first().click();
    await expect(page).toHaveURL(new RegExp(`sessionRecordingId=${session}`));
    await page.goto(`${replay}?console=nothing+like+this&min=0`);
    await expect(page.getByText("No recording fits")).toBeVisible();
    await expect(rows).toHaveCount(0);
  });

  const stranger = await browser.newContext({ baseURL: api });
  const shared = await stranger.newPage();
  await watch(shared);
  await test.step("share", async () => {
    await page.goto(`${replay}/${session}`);
    await page.getByRole("button", { name: "Share", exact: true }).click();
    await page.getByRole("menuitem", { name: "Share public link" }).click();
    await page.getByRole("switch", { name: "Share with a link" }).click();
    const text = await page.getByTitle(/\/shared\/\w+/).first().getAttribute("title");
    await shared.goto(text?.match(/\/shared\/\w+/)?.[0] ?? "");
    await expect(shared.frameLocator('iframe[title="Recorded page"]').getByRole("heading", { name: "First tab" })).toBeVisible();
    await expect(shared.getByRole("button", { name: /The basket is broken 1/ }).first()).toBeVisible();
    await shot("shared-recording-real", { page: shared });
    expect((await shared.request.get(`/api/projects/${data.team.id}/session_recordings/${session}`)).status()).toBe(401);
  });

  await test.step("delete", async () => {
    await page.goto(`${replay}/${session}`);
    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Delete recording" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Delete recording" }).click();
    await expect(page).toHaveURL(new RegExp(`${replay}(\\?|$)`));
    await page.goto(`${replay}/${session}`);
    await expect(page.getByText("This recording does not exist")).toBeVisible();
    await shared.reload();
    await expect(shared.getByRole("heading", { name: "This link does not work" })).toBeVisible();
  });
  await stranger.close();
  // Its picture, as on the page itself, and nothing else.
  expect([...new Set(outside)], "requests of the recorded page while it is played").toEqual(["https://outside.example/logo.png"]);
});
