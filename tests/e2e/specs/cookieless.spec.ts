// The real posthog-js without cookies, on a page of another origin: from the warning that its
// events are dropped, over the switch in the settings, to the visitors in web analytics.
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

const AGENT = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/";

test("visitors without cookies are counted once somebody allows it", async ({ page, browser, baseURL, data, shot }) => {
  test.setTimeout(120_000);
  const config = JSON.stringify({ api_host: baseURL, opt_out_useragent_filter: true, cookieless_mode: "always", autocapture: false });
  const server = createServer((_, response) => {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    response.end(`<!doctype html><html><head><title>Shop</title><script src="${baseURL}/static/array.js" crossorigin="anonymous"></script>
      <script>posthog.init(${JSON.stringify(data.team.token)}, {...${config}, loaded: () => { window.loaded = true }})</script></head>
      <body><h1>Shop</h1></body></html>`);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const site = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  /** A browser that opens these pages, and has nothing stored afterwards. */
  const visit = async (version: number, paths: string[], login?: string) => {
    const context = await browser.newContext({ userAgent: `${AGENT}${version}.0.0.0 Safari/537.36` });
    const tab: Page = await context.newPage();
    for (const path of paths) {
      const sent = tab.waitForResponse((answer) => /\/(e|i\/v0\/e|i\/v1\/[a-z/]+)\/?(\?|$)/.test(answer.url()) && answer.request().method() === "POST");
      await tab.goto(site + path);
      await tab.waitForFunction("window.loaded === true");
      expect((await sent).status()).toBe(200);
    }
    if (login !== undefined) await tab.evaluate((id) => (window as any).posthog.capture("signed up", { plan: id }), login);
    const kept = await tab.evaluate("[document.cookie, ...Object.keys(localStorage), ...Object.keys(sessionStorage)].filter(Boolean)");
    expect(kept).toEqual([]);
    expect(await context.cookies()).toEqual([]);
    await tab.waitForTimeout(login === undefined ? 0 : 4000);
    await context.close();
  };
  try {
    await visit(120, ["/before"]);
    await expect(async () => {
      await page.goto(`/project/${data.team.id}/data-management/ingestion-warnings`);
      await expect(page.getByRole("row", { name: /Cookieless tracking is off/ })).toBeVisible({ timeout: 2000 });
    }).toPass({ timeout: 40_000 });
    expect(await data.api.events(data.team)).toEqual([]);
    await shot("cookieless-warning");

    await page.getByRole("row", { name: /Cookieless tracking is off/ }).getByRole("button", { name: "Show details" }).click();
    await page.getByRole("link", { name: "Open the settings" }).click();
    const allow = page.getByRole("switch", { name: /Count visitors without cookies/ });
    await expect(allow).not.toBeChecked();
    await allow.click();
    await expect(page.getByText("Project settings saved")).toBeVisible();
    await shot("cookieless-setting");
    await page.reload();
    await expect(allow).toBeChecked();

    // The server keeps the settings of a project for some seconds.
    await expect(async () => {
      await visit(121, ["/ready"]);
      await expect.poll(async () => (await data.api.events(data.team)).length, { timeout: 4000 }).toBeGreaterThan(0);
    }).toPass({ timeout: 60_000 });
    await visit(122, ["/", "/pricing"], "pro");
    await visit(123, ["/"]);
    const stored = async () => (await data.api.events(data.team)).filter(({ properties }) => /\/(pricing)?$/.test(String(properties.$pathname)));
    await expect.poll(async () => (await stored()).map(({ event }) => event).filter((event) => event !== "$pageleave").sort(), { timeout: 30_000 }).toEqual([
      "$pageview", "$pageview", "$pageview", "signed up",
    ]);
    const events = await stored();
    const of = (version: number) => events.filter(({ properties }) => Number(properties.$browser_version) === version);
    for (const version of [122, 123]) {
      const [ids, sessions] = [new Set(of(version).map(({ distinct_id }) => distinct_id)), new Set(of(version).map(({ properties }) => properties.$session_id))];
      expect(ids.size, "one visitor for each browser, over all its pages").toBe(1);
      expect(sessions.size).toBe(1);
      expect([...ids][0]).toMatch(/^cookieless_/);
      expect([...sessions][0]).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7/);
    }
    expect(of(122)[0].distinct_id).not.toBe(of(123)[0].distinct_id);
    for (const { properties } of events) {
      expect(Object.keys(properties)).not.toContain("$ip");
      expect(Object.keys(properties)).not.toContain("$raw_user_agent");
      expect(JSON.stringify(properties)).not.toContain("127.0.0.1\"");
    }

    await page.goto(`/project/${data.team.id}/web`);
    const seen = new Set((await data.api.events(data.team)).map(({ distinct_id }) => distinct_id)).size;
    await expect(page.getByRole("region", { name: "Summary" }).getByRole("button", { name: new RegExp(`^Visitors ${seen}`) })).toBeVisible();
  } finally {
    server.close();
  }
});
