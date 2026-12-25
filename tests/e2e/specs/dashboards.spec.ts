// Dashboards, sharing, search and the home page on the real server, with the events of a small shop.
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

const heading = (page: Page, name: string, level = 1) => page.getByRole("heading", { level, name });
const HEADERS = { "content-type": "application/json" };

/** Answers of the server that a page did not expect. */
function failuresOf(page: Page): string[] {
  const failed: string[] = [];
  page.on("pageerror", (error) => failed.push(String(error)));
  page.on("response", (answer) => {
    if (answer.status() >= 400) failed.push(`${answer.status()} ${answer.request().method()} ${new URL(answer.url()).pathname}`);
  });
  return failed;
}

async function send(page: Page, team: number | string, method: "POST" | "PATCH", path: string, data: unknown) {
  const origin = new URL(page.url()).origin;
  const answer = await page.request.fetch(`/api/projects/${team}/${path}`, { method, headers: { ...HEADERS, origin }, data });
  expect(answer.status(), `${method} ${path}: ${await answer.text()}`).toBeLessThan(300);
  return (await answer.json()) as Record<string, any>;
}

const trends = (event: string, more = {}) => ({
  kind: "InsightVizNode",
  source: { kind: "TrendsQuery", series: [{ kind: "EventsNode", event, name: event, math: "dau" }], interval: "day", dateRange: { date_from: "-30d" }, ...more },
});

/** The panel at the right has what is done less often. It stays open for the next page. */
async function inPanel(page: Page, name: string) {
  const open = page.getByRole("button", { name: "Open the panel with actions and details" });
  const action = page.getByRole("button", { name, exact: true });
  await expect(open.or(action).first()).toBeVisible();
  if (await open.isVisible()) await open.click();
  await action.click();
}

/** Makes a tile one row taller. That saves itself. */
async function makeTaller(page: Page, name: string) {
  await page.getByRole("button", { name: `Options of ${name}` }).click();
  await page.getByRole("menuitem", { name: "Size and place" }).click();
  await page.getByRole("menuitem", { name: "Taller" }).click();
}

async function make(page: Page, team: number | string) {
  await page.goto(`/project/${team}/home`);
  await expect(heading(page, "Home")).toBeVisible();
  const insights = [];
  for (const [name, query] of [
    ["Visitors", trends("$pageview")],
    ["Buyers", trends("order completed", { trendsFilter: { display: "BoldNumber" }, properties: [{ key: "email", type: "person", operator: "is_not", value: "boss@example.test" }] })],
    ["Browsers", { kind: "DataVisualizationNode", source: { kind: "HogQLQuery", query: "SELECT properties.$browser AS browser, count() AS visits FROM events WHERE event = '$pageview' GROUP BY browser ORDER BY browser" } }],
  ] as const) {
    insights.push(await send(page, team, "POST", "insights/", { name, query, saved: true }));
  }
  const dashboard = await send(page, team, "POST", "dashboards/", {
    name: "Shop today",
    tiles: insights.map(({ id }, index) => ({ insight: id, layouts: { sm: { x: (index % 2) * 6, y: Math.floor(index / 2) * 4, w: 6, h: 4 } } })),
  });
  return { insights, dashboard };
}

test("a dashboard from a template shows the events", async ({ page, data, shot }) => {
  await data.shop();
  const failed = failuresOf(page);
  await page.goto(`/project/${data.team.id}/dashboard`);
  await page.getByRole("button", { name: "New dashboard" }).first().click();
  await page.getByRole("dialog", { name: "Create a dashboard" }).getByRole("button", { name: "Website traffic" }).click();
  await expect(heading(page, "Website traffic")).toBeVisible();
  // 40 shoppers, each with visits in the last two weeks.
  await expect(heading(page, "Page views", 2)).toBeVisible();
  await expect(page.getByText("Calculating…")).toHaveCount(0);
  await expect(page.getByText(/has a mistake|could not be|does not work/)).toHaveCount(0);
  await shot("dashboard-template");
  await page.goto(`/project/${data.team.id}/dashboard`);
  await expect(page.getByRole("link", { name: /Website traffic/ })).toBeVisible();
  expect(failed).toEqual([]);
});

test("filters, text, layout and people of a dashboard", async ({ page, data, shot }) => {
  // The cohort alone may take the usual 30 seconds.
  test.setTimeout(90_000);
  await data.shop();
  const { dashboard } = await make(page, data.team.id);
  const failed = failuresOf(page);
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  const table = page.getByRole("table");
  await expect(table.getByRole("cell", { name: "Firefox" })).toBeVisible();
  await expect(page.getByText("10", { exact: true }).first(), "every fourth shopper bought").toBeVisible();
  await shot("dashboard");

  // A filter for everybody: only the pro plan, which are the buyers.
  const filters = { properties: [{ key: "plan", type: "person", operator: "exact", value: ["pro"] }] };
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}?filters=${encodeURIComponent(JSON.stringify(filters))}`);
  await page.getByRole("button", { name: "Save filters" }).click();
  await expect(page.getByRole("button", { name: "Save filters" })).toHaveCount(0);
  await page.reload();
  await expect(page.getByRole("button", { name: "Filters (1)" })).toBeVisible();

  // The people behind the number are those that the dashboard counts.
  await page.getByRole("button", { name: /^10/ }).first().click();
  const people = page.getByRole("dialog").getByRole("listitem");
  await expect(people).toHaveCount(10);
  await expect(page.getByRole("dialog")).toContainText("Shopper 4");
  await expect(page.getByRole("dialog")).not.toContainText("Shopper 5");
  await shot("dashboard-people", { phone: false });
  // Kept as a cohort they are the same, without the filter of the dashboard anywhere near.
  await page.getByRole("button", { name: "Save as cohort" }).click();
  await expect(page.getByText(/changing them later does not change the cohort/)).toBeVisible();
  await page.getByLabel("Name", { exact: true }).fill("Pro buyers");
  await page.getByRole("button", { name: "Save cohort" }).click();
  await expect(page.getByRole("link", { name: "Open cohort" })).toBeVisible();
  const cohort = async () => (await (await page.request.get(`/api/projects/${data.team.id}/cohorts/`)).json()).results.find(({ name }: any) => name === "Pro buyers");
  await expect.poll(async () => (await cohort())?.count, { timeout: 30_000 }).toBe(10);
  await page.getByRole("dialog", { name: "Cohort saved" }).getByText("Close", { exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Cohort saved" })).toHaveCount(0);
  await page.getByRole("dialog").getByRole("button", { name: "Close" }).click();

  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: "Text" }).click();
  await page.getByRole("dialog", { name: "Add text" }).getByRole("textbox", { name: "Text" }).fill("## Goals");
  await page.getByRole("button", { name: "Add text" }).click();
  await expect(heading(page, "Goals", 2)).toBeVisible();
  await makeTaller(page, "Visitors");
  const saved = async () => (await (await page.request.get(`/api/projects/${data.team.id}/dashboards/${dashboard.id}/?basic=true`)).json()).tiles;
  await expect.poll(async () => (await saved()).find((tile: any) => tile.insight?.name === "Visitors").layouts.sm.h).toBe(5);
  await page.reload();
  await expect(heading(page, "Goals", 2)).toBeVisible();
  expect(failed).toEqual([]);
});

test("one breakdown for all insights of a dashboard", async ({ page, data, browser, baseURL, shot }) => {
  await data.shop();
  const team = data.team.id;
  const { dashboard } = await make(page, team);
  const failed = failuresOf(page);
  await page.goto(`/project/${team}/dashboard/${dashboard.id}`);
  const tile = (on: Page, name: string) => on.locator("section").filter({ has: heading(on, name, 2) });
  await expect(tile(page, "Browsers").getByRole("cell", { name: "Firefox" })).toBeVisible();
  // Tiles have no legend, and the chart says in words what it draws.
  const visitors = (on: Page) => tile(on, "Visitors").getByRole("application");
  await expect(visitors(page)).not.toHaveAccessibleName(/Firefox/);
  await page.getByRole("button", { name: "Breakdown", exact: true }).click();
  await page.getByRole("button", { name: "Add breakdown" }).click();
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type("$browser");
  await page.getByRole("option", { name: "Browser", exact: true }).first().click(); // Of the event, not of the person.
  await page.keyboard.press("Escape");
  for (const name of ["Chrome", "Firefox", "Safari"]) await expect(visitors(page)).toHaveAccessibleName(new RegExp(name));
  await page.getByRole("button", { name: "Save filters" }).click();
  await expect(page.getByRole("button", { name: "Save filters" })).toHaveCount(0);
  const saved = await (await page.request.get(`/api/projects/${team}/dashboards/${dashboard.id}/?basic=true`)).json();
  expect(saved.filters).toEqual({ breakdown_filter: { breakdown: "$browser", breakdown_type: "event" } });
  await page.reload();
  await expect(page.getByRole("button", { name: "Breakdown by Browser" })).toBeVisible();
  await expect(visitors(page)).toHaveAccessibleName(/Firefox/);
  // One number cannot show all of them, and says so.
  await expect(tile(page, "Buyers")).toContainText(/Only (Chrome|Firefox|Safari), the first of 3 values/);
  // SQL that does not ask for it stays as it is.
  await expect(tile(page, "Browsers").getByRole("cell", { name: "Firefox" })).toBeVisible();
  await expect(page.getByText(/has a mistake|could not be|does not work/)).toHaveCount(0);
  // Everything is drawn again when a phone is turned.
  const isDrawn = async () => {
    await expect(tile(page, "Buyers").getByText(/^\d+$/)).toBeVisible();
    await expect(tile(page, "Visitors").locator(".chart-body canvas").first()).toBeVisible();
  };
  await isDrawn();
  await shot("dashboard-breakdown", { phone: false });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth), "the tiles fit a phone").toBeLessThanOrEqual(390);
  await isDrawn();
  await page.setViewportSize({ width: 844, height: 390 });
  await isDrawn();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await isDrawn();
  await shot("dashboard-breakdown-phone", { sizes: false });

  const { access_token } = await send(page, team, "PATCH", `dashboards/${dashboard.id}/sharing/`, { enabled: true });
  const visitor = await (await browser.newContext({ baseURL })).newPage();
  await visitor.goto(`/shared/${access_token}`);
  await expect(visitors(visitor)).toHaveAccessibleName(/Firefox/);
  await visitor.context().close();
  expect(failed).toEqual([]);
});

test("a shared link shows the dashboard and nothing else", async ({ page, data, browser, baseURL, shot }) => {
  await data.shop();
  const { dashboard, insights } = await make(page, data.team.id);
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await page.getByRole("button", { name: "Share", exact: true }).click();
  await page.getByRole("switch", { name: "Share with a link" }).click();
  const link = await page.getByText(/\/shared\/\w+$/).textContent();
  await page.getByRole("button", { name: "Add password" }).click();
  await page.getByLabel("Password", { exact: true }).fill("open sesame");
  await page.getByRole("button", { name: "Add", exact: true }).last().click();
  await expect(page.getByText("This password is shown only once.")).toBeVisible();

  const visitor = await (await browser.newContext({ baseURL })).newPage();
  const failed = failuresOf(visitor);
  const bodies: Promise<string>[] = [];
  visitor.on("response", (answer) => {
    if (answer.url().includes("/api/")) bodies.push(answer.text().catch(() => ""));
  });
  await visitor.goto(new URL(link ?? "").pathname);
  await visitor.getByLabel("Password").fill("open sesame");
  await visitor.getByRole("button", { name: "Open" }).click();
  await expect(heading(visitor, "Shop today")).toBeVisible();
  await expect(visitor.getByRole("cell", { name: "Firefox" })).toBeVisible();
  await expect(visitor.getByText("10", { exact: true }).first()).toBeVisible();
  await shot("shared", { page: visitor });
  const text = (await Promise.all(bodies)).join("\n");
  expect(text).toContain("Shop today");
  for (const secret of ["boss@example.test", data.accounts.email, "GROUP BY", data.team.token]) expect(text, secret).not.toContain(secret);
  expect(failed).toEqual([]);
  // The link is no way into the project.
  for (const path of [`dashboards/${dashboard.id}/`, `insights/${insights[0]?.short_id}/`, "persons/"]) {
    expect((await visitor.request.get(`/api/projects/${data.team.id}/${path}`)).status(), path).toBe(401);
  }

  // Another site may show the embedded page, but not the app.
  const policy = async (path: string) => (await visitor.request.get(path, { headers: { accept: "text/html" } })).headers()["content-security-policy"];
  expect(await policy((link ?? "").replace(/.*\/shared/, "/embedded"))).toContain("frame-ancestors *");
  expect(await policy("/login")).toContain("frame-ancestors 'self'");

  // Without its last password nobody gets in, until somebody lets everyone in.
  await page.reload();
  await page.getByRole("button", { name: /^Sharing/ }).click();
  await page.getByRole("button", { name: /^Remove password/ }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Remove password" }).click();
  await expect(page.getByText(/Nobody can open the link now/)).toBeVisible();
  await visitor.reload();
  await expect(heading(visitor, "Nobody can open this link now")).toBeVisible();
  await page.getByRole("switch", { name: "Ask for a password" }).click();
  await page.getByRole("button", { name: "Let everyone in" }).click();
  await expect(page.getByRole("switch", { name: "Ask for a password" })).not.toBeChecked();
  await visitor.reload();
  await expect(heading(visitor, "Shop today")).toBeVisible();

  await page.getByRole("switch", { name: "Share with a link" }).click();
  await expect(page.getByText(/\/shared\/\w+$/)).toHaveCount(0);
  await visitor.reload();
  await expect(heading(visitor, "This link does not work")).toBeVisible();
  await visitor.context().close();
});

test("quick filters and colours of a dashboard", async ({ page, data, browser, baseURL, shot }) => {
  test.setTimeout(90_000);
  await data.shop(12);
  const team = data.team.id;
  await page.goto(`/project/${team}/home`);
  const failed = failuresOf(page);
  const broken = { breakdownFilter: { breakdown: "$browser", breakdown_type: "event" } };
  // Something nobody sees: the insight has its own colour for Chrome, and the dashboard counts more.
  const own = { trendsFilter: { display: "ActionsBarValue", resultCustomizations: { '{"series":0,"breakdown_value":["Chrome"]}': { assignmentBy: "value", color: "preset-7" } } } };
  const first = await send(page, team, "POST", "insights/", { name: "Visits", query: trends("$pageview", { ...broken, ...own }), saved: true });
  const second = await send(page, team, "POST", "insights/", { name: "Items", query: trends("item added", { ...broken, trendsFilter: { display: "ActionsPie" } }), saved: true });
  const at = (x: number) => ({ sm: { x, y: 0, w: 6, h: 5 } });
  const board = await send(page, team, "POST", "dashboards/", { name: "In colour", tiles: [{ insight: first.id, layouts: at(0) }, { insight: second.id, layouts: at(6) }] });
  const address = `/project/${team}/dashboard/${board.id}`;
  const visits = page.locator("section").filter({ has: heading(page, "Visits", 2) });
  await page.goto(address);
  await expect(visits).toContainText("Firefox");

  // A quick filter with one choice, made on the page.
  await inPanel(page, "Quick filters");
  await page.getByRole("button", { name: "New quick filter" }).click();
  await page.getByRole("textbox", { name: "Name", exact: true }).fill("Browser");
  await page.getByRole("combobox", { name: /^Property/ }).click();
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type("$browser");
  await page.getByRole("option", { name: "Browser", exact: true }).first().click();
  await page.getByRole("textbox", { name: "Name of choice 1" }).fill("Only Chrome");
  await page.getByRole("textbox", { name: "Value of choice 1" }).fill("Chrome");
  await page.getByRole("button", { name: "Save filter" }).click();
  await expect(page.getByRole("checkbox", { name: /Browser/ })).toBeChecked();
  await shot("dashboard-quick-filters-dialog");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByRole("combobox", { name: "Browser", exact: true }).click();
  await page.getByRole("option", { name: "Only Chrome" }).click();
  await expect(visits).not.toContainText("Firefox");
  await expect(page).toHaveURL(/quick_filters=/);
  await shot("dashboard-quick-filter");
  // It is in the address, and the dashboard has not changed.
  await page.reload();
  await expect(visits).toContainText("Chrome");
  await expect(visits).not.toContainText("Firefox");
  const saved = await (await page.request.get(`/api/projects/${team}/dashboards/${board.id}/`)).json();
  expect(saved.filters.properties ?? []).toEqual([]);
  await page.goto(address);
  await expect(visits).toContainText("Firefox");

  // One colour for Chrome, on all tiles.
  await inPanel(page, "Customize colours");
  await page.getByRole("button", { name: "Colour of Chrome" }).click();
  await page.getByRole("menuitem", { name: "Red" }).click();
  await shot("dashboard-colours-dialog");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await shot("dashboard-colours");
  const stored = await (await page.request.get(`/api/projects/${team}/dashboards/${board.id}/`)).json();
  // As PostHog stores it.
  expect(stored.breakdown_colors).toEqual([{ breakdownValue: "Chrome", breakdownType: "event", breakdownProperty: "event::$browser", colorToken: "preset-5", source: "manual" }]);

  // A theme of its own, which a visitor sees as well.
  const theme = await send(page, team, "POST", "data_color_themes/", { name: "Ours", colors: ["#112233", "#445566", "#778899", "#aabbcc", "#ff0088"] });
  await send(page, team, "PATCH", `dashboards/${board.id}/`, { data_color_theme_id: theme.id });
  await page.reload();
  await expect(visits).toContainText("Chrome");
  const { access_token } = await send(page, team, "PATCH", `dashboards/${board.id}/sharing/`, { enabled: true, settings: { theme: "dark", whitelabel: true } });
  const visitor = await (await browser.newContext({ baseURL })).newPage();
  await visitor.goto(`/shared/${access_token}`);
  await expect(visitor.getByText("Chrome").first()).toBeVisible();
  await expect(visitor).toHaveTitle("In colour");
  for (const shown of [page, visitor]) {
    // The fifth colour of the theme, by the place that is stored for Chrome.
    await expect.poll(() => shown.evaluate(() => [...document.querySelectorAll("[style*='--chart-5']")].map((one) => getComputedStyle(one).getPropertyValue("--chart-5").trim()))).toContain("#ff0088");
  }
  await expect(visitor.locator("html")).toHaveAttribute("data-theme", "dark");
  await shot("dashboard-colours-shared", { page: visitor });
  await visitor.context().close();
  expect(failed).toEqual([]);
});

test("the home page and the search", async ({ page, data, shot }) => {
  test.setTimeout(60_000);
  await data.shop(12);
  const { dashboard } = await make(page, data.team.id);
  const failed = failuresOf(page);
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await inPanel(page, "Set as homepage of the project");
  await expect(page.getByRole("button", { name: "No longer the homepage of the project" })).toBeVisible();
  await page.goto(`/project/${data.team.id}/home`);
  await expect(heading(page, "Shop today", 2)).toBeVisible();
  await expect(page.getByRole("cell", { name: "Firefox" })).toBeVisible();
  await shot("home");
  await page.keyboard.press("Control+K");
  // The home page has a box of its own behind it.
  const search = page.getByRole("dialog", { name: "Search and commands" });
  await search.getByRole("combobox", { name: /Search/ }).fill("visit");
  await search.getByRole("option", { name: "Visitors" }).click();
  await expect(heading(page, "Visitors")).toBeVisible();
  expect(failed).toEqual([]);
});

test("groups, buttons and widgets of a dashboard", async ({ page, data, browser, baseURL, shot }) => {
  await data.shop(12);
  const team = data.team.id;
  const { insights } = await make(page, team);
  const at = (x: number, y: number, w: number, h: number) => ({ sm: { x, y, w, h } });
  const board = await send(page, team, "POST", "dashboards/", {
    name: "In groups",
    groups: { traffic: { title: "Traffic", color: "green" }, money: { title: "Money", collapsed: true } },
    tiles: [
      { button_tile: { url: "https://example.com/handbook", text: "Handbook" }, layouts: at(0, 0, 4, 1) },
      { insight: insights[0]?.id, group_key: "traffic", layouts: at(0, 1, 6, 4) },
      { insight: insights[2]?.id, group_key: "traffic", layouts: at(6, 1, 6, 4) },
      { insight: insights[1]?.id, group_key: "money", layouts: at(0, 5, 6, 3) },
      { widget: { widget_type: "session_replay_list", name: "" }, layouts: at(0, 8, 6, 3) },
    ],
  });
  const failed = failuresOf(page);
  await page.goto(`/project/${team}/dashboard/${board.id}`);
  await expect(page.getByRole("link", { name: "Handbook" })).toHaveAttribute("href", "https://example.com/handbook");
  const traffic = page.getByRole("region", { name: "Traffic" });
  await expect(traffic.getByRole("cell", { name: "Firefox" })).toBeVisible();
  await expect(heading(page, "Buyers", 2)).toHaveCount(0);
  await page.getByRole("button", { name: /^Money/ }).click();
  await expect(heading(page, "Buyers", 2)).toBeVisible();
  await shot("dashboard-groups");

  // A tile that gets taller moves the groups below it.
  await makeTaller(page, "Visitors");
  const saved = async () => (await (await page.request.get(`/api/projects/${team}/dashboards/${board.id}/?basic=true`)).json()).tiles;
  await expect.poll(async () => (await saved()).find((tile: any) => tile.insight?.name === "Buyers").layouts.sm.y).toBe(6);

  await page.getByRole("button", { name: "Customize" }).click();
  await page.getByRole("radio", { name: "Tabs" }).click();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("tablist", { name: "Groups of tiles" }).getByRole("tab")).toHaveText(["Traffic", "Money", "Other tiles"]);
  await page.getByRole("tab", { name: "Money" }).click();
  await expect(heading(page, "Buyers", 2)).toBeVisible();
  await expect(heading(page, "Visitors", 2)).toHaveCount(0);
  await shot("dashboard-tabs");
  expect(failed).toEqual([]);

  const { access_token } = await send(page, team, "PATCH", `dashboards/${board.id}/sharing/`, { enabled: true });
  const visitor = await (await browser.newContext({ baseURL })).newPage();
  await visitor.goto(`/shared/${access_token}`);
  await visitor.getByRole("tab", { name: "Other tiles" }).click();
  await expect(visitor.getByRole("link", { name: "Handbook" })).toBeVisible();
  await expect(visitor.getByText("This is only shown to people with an account.")).toBeVisible();
  await visitor.context().close();
});

test("widgets of a moved dashboard show their lists @slow", async ({ page, data, browser, baseURL, shot }) => {
  // Uploads of recordings wait up to 30 s for others, to share a file.
  test.setTimeout(120_000);
  const team = data.team.id;
  const now = Date.now();
  const session = (n: number) => `0197c5a0-0002-7000-8000-00000000000${n}`;
  for (const [n, clicks] of [[1, 1], [2, 3], [3, 2]] as const) {
    const items = [
      { type: 4, timestamp: now - 9000, data: { href: `https://shop.example.test/${n}`, width: 1280, height: 720 } },
      ...Array.from({ length: clicks }, (_, at) => ({ type: 3, timestamp: now - 8000 + at * 500, data: { source: 2, type: 2, id: 1 } })),
    ];
    const properties = { token: data.team.token, distinct_id: `watcher-${n}`, $session_id: session(n), $window_id: session(n), $lib: "web", $snapshot_data: items };
    expect((await page.request.post("/s/", { data: [{ event: "$snapshot", properties }] })).status()).toBe(200);
  }
  const frame = { filename: "https://shop.example.test/app.js", function: "pay", lineno: 4, colno: 7, in_app: true, platform: "web:javascript" };
  const exception = (type: string) => ({ $exception_list: [{ type, value: "secret detail", mechanism: { handled: false, type: "generic" }, stacktrace: { type: "raw", frames: [frame] } }], $exception_level: "error" });
  await data.capture([
    ...[1, 2, 3].map((n) => ({ event: "$pageview", distinct_id: `watcher-${n}`, properties: { $session_id: session(n), env: n === 1 ? "test" : "live" } })),
    ...["ann", "bob"].map((distinct_id) => ({ event: "$exception", distinct_id, properties: exception("PaymentError") })),
    { event: "$exception", distinct_id: "ann", properties: exception("TypoError") },
  ]);
  const record = { timeUnixNano: `${now - 20_000}000000`, severityText: "ERROR", body: { stringValue: "payment refused" } };
  const quiet = { ...record, severityText: "INFO", body: { stringValue: "basket opened" } };
  const resource = { attributes: [{ key: "service.name", value: { stringValue: "checkout" } }] };
  const logs = await page.request.post("/i/v1/logs", {
    headers: { authorization: `Bearer ${data.team.token}` },
    data: { resourceLogs: [{ resource, scopeLogs: [{ logRecords: [record, quiet] }] }] },
  });
  expect(logs.status()).toBe(200);
  for (const n of [1, 2, 3]) {
    await expect(async () => expect((await data.api.recording(data.team, session(n))).length).toBeGreaterThan(0)).toPass({ timeout: 60_000 });
  }

  await page.goto(`/project/${team}/home`);
  const survey = await send(page, team, "POST", "surveys/", { name: "Checkout", type: "popover", questions: [{ type: "open", question: "How was it?" }] });
  await send(page, team, "POST", `surveys/${survey.id}/launch/`, {});
  await data.capture([{ event: "survey sent", distinct_id: "ann", properties: { $survey_id: survey.id, $survey_response: "Smooth" } }]);
  const experiment = await send(page, team, "POST", "experiments/", {
    name: "Short form", description: "", feature_flag_key: "short-form",
    feature_flag: { filters: { groups: [{ rollout_percentage: 100 }], multivariate: { variants: [{ key: "control", rollout_percentage: 50 }, { key: "test", rollout_percentage: 50 }] } } },
  });

  const board = await send(page, team, "POST", "dashboards/", { name: "Moved over" });
  const live = { env: { filterId: "env", propertyName: "env", optionId: "live", operator: "exact", value: "live" } };
  const widgets: [string, string, unknown][] = [
    ["session_replay_list", "Videos", { limit: 5, orderBy: "click_count", widgetFilters: live }],
    ["error_tracking_list", "", { orderBy: "users" }],
    ["activity_events_list", "Views", { eventName: "$pageview", widgetFilters: live }],
    ["experiments_list", "Trials", {}],
    ["experiment_results", "Trial", { experimentId: experiment.id }],
    ["survey_results", "Answers", { surveyId: survey.id }],
    ["logs_list", "Lines", { severityLevels: ["error"] }],
    ["metrics_table", "Numbers", { columns: [] }],
    ["made_up_later", "Future", { a: 1 }],
    ["session_replay_list", "Newer", { nobodyKnows: true }],
  ];
  // Straight into the table, as the migration leaves them.
  for (const [index, [widget_type, name, config]] of widgets.entries()) {
    const widget = JSON.stringify({ widget_type, name, description: "", config });
    const layouts = JSON.stringify({ sm: { x: (index % 2) * 6, y: Math.floor(index / 2) * 4, w: 6, h: 4 } });
    await data.sql(`INSERT INTO dashboard_tiles (team_id, dashboard_id, widget, layouts) VALUES (${team}, ${board.id}, '${widget}', '${layouts}');`);
  }
  const failed = failuresOf(page);
  await page.goto(`/project/${team}/dashboard/${board.id}`);
  // Those with `env` live, the one with the most clicks first.
  const people = page.getByRole("table", { name: "Videos" }).getByRole("link");
  await expect(people).toHaveText([/watcher-2/, /watcher-3/]);
  await expect(page.getByRole("table", { name: "Top issues" }).getByRole("link")).toHaveText([/PaymentError/, /TypoError/]);
  await expect(page.getByRole("table", { name: "Views" }).getByRole("row")).toHaveCount(3);
  await page.getByRole("heading", { name: "Lines" }).scrollIntoViewIfNeeded();
  await expect(page.getByRole("table", { name: "Trials" })).toContainText("Short form");
  await expect(page.getByText("Results are here once the experiment runs.")).toBeVisible();
  await expect(page.getByRole("table", { name: "Responses to Checkout" })).toContainText("Smooth");
  await expect(page.getByRole("table", { name: "Lines" })).toContainText("payment refused");
  await expect(page.getByRole("table", { name: "Lines" })).not.toContainText("basket opened");
  await page.getByRole("heading", { name: "Newer" }).scrollIntoViewIfNeeded();
  await expect(page.getByText(/uses nobodyKnows, which this server cannot apply/)).toBeVisible();
  await expect(page.getByText(/cannot show this kind of widget/)).toHaveCount(2);
  await shot("dashboard-widgets");

  // One that could not be shown gets settings that work, and a new one is added.
  await page.getByRole("button", { name: "Options of Newer" }).click();
  await page.getByRole("menuitem", { name: "Edit settings" }).click();
  await page.getByRole("button", { name: "Remove it" }).click();
  await page.getByRole("combobox", { name: "Sort by" }).click();
  await page.getByRole("option", { name: "Clicks" }).click();
  await shot("dashboard-widget-settings");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("table", { name: "Newer" }).getByRole("link")).toHaveText([/watcher-2/, /watcher-3/, /watcher-1/]);
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: "Widget" }).click();
  await page.getByRole("dialog", { name: "Add widgets" }).getByRole("checkbox", { name: "Top issues" }).click();
  await page.getByRole("button", { name: "Add widget", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Add widgets" })).toHaveCount(0);
  // There is one with this name already. The new one is at the end.
  await expect(page.getByRole("button", { name: "Options of Top issues" })).toHaveCount(2);
  await page.getByRole("button", { name: "Options of Top issues" }).last().click();
  await page.getByRole("menuitem", { name: "Edit settings" }).click();
  await page.getByRole("textbox", { name: "Name" }).fill("By severity");
  await page.getByRole("combobox", { name: "Sort by" }).click();
  await page.getByRole("option", { name: "Severity" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  // It gets its list once it is in sight.
  await heading(page, "By severity", 2).scrollIntoViewIfNeeded();
  await expect(page.getByRole("table", { name: "By severity" }).getByRole("link")).toHaveCount(2);
  expect(failed).toEqual([]);

  // Someone with the link sees names, and the server tells nothing else.
  const { access_token } = await send(page, team, "PATCH", `dashboards/${board.id}/sharing/`, { enabled: true });
  const visitor = await (await browser.newContext({ baseURL })).newPage();
  const answers: Promise<string>[] = [];
  visitor.on("response", (answer) => {
    if (answer.url().includes("/api/")) answers.push(answer.text().catch(() => ""));
  });
  await visitor.goto(`/shared/${access_token}`);
  await expect(heading(visitor, "Videos", 2)).toBeVisible();
  await expect(visitor.getByText("This is only shown to people with an account.")).toHaveCount(widgets.length + 1);
  const told = (await Promise.all(answers)).join("\n");
  for (const secret of ["watcher-", "PaymentError", "secret detail", "Smooth", "payment refused", "nobodyKnows", session(2)]) expect(told, secret).not.toContain(secret);
  expect((await visitor.request.get(`/api/projects/${team}/session_recordings`)).status()).toBe(401);
  await visitor.context().close();
});

test("several dashboards are deleted from the list", async ({ page, data }) => {
  const team = data.team.id;
  const { insights, dashboard } = await make(page, team);
  await send(page, team, "POST", "dashboards/", { name: "Also visitors", tiles: [{ insight: insights[0]?.id }] });
  await send(page, team, "POST", "dashboards/", { name: "Stays", tiles: [{ insight: insights[1]?.id }] });
  await page.goto(`/project/${team}/dashboard`);
  for (const name of ["Shop today", "Also visitors"]) {
    await page.getByRole("row").filter({ has: page.getByRole("link", { name, exact: true }) }).getByRole("checkbox", { name: "Select this row" }).click();
  }
  await page.getByRole("group", { name: "Selected rows" }).getByRole("button", { name: "Delete selected" }).click();
  const dialog = page.getByRole("alertdialog", { name: "Delete 2 dashboards?" });
  await dialog.getByRole("combobox", { name: "Insights on them" }).click();
  await page.getByRole("option", { name: "Delete insights that are on no other dashboard" }).click();
  await dialog.getByRole("button", { name: "Delete 2 dashboards" }).click();
  await expect(page.getByText("2 dashboards deleted")).toBeVisible();
  await expect(page.getByRole("link", { name: "Stays" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Shop today" })).toHaveCount(0);
  const status = async (path: string) => (await page.request.get(`/api/projects/${team}/${path}/`)).status();
  expect(await status(`dashboards/${dashboard.id}`)).toBe(404);
  // On both that are gone, and on the one that stays.
  expect(await status(`insights/${insights[0]?.id}`)).toBe(404);
  expect(await status(`insights/${insights[1]?.id}`)).toBe(200);

  await page.getByRole("button", { name: "Recently deleted" }).click();
  await page.getByRole("button", { name: "Bring back Shop today" }).click();
  await expect(page.getByText("The dashboard is back")).toBeVisible();
  await expect(page.getByRole("button", { name: "Bring back Also visitors" })).toBeVisible();
  await page.getByRole("dialog").getByRole("button", { name: "Close" }).click();
  await page.getByRole("link", { name: "Shop today" }).click();
  // Its insights came back too.
  await expect(heading(page, "Visitors", 2)).toBeVisible();
});

test("a text is written in one box that shows its form, and an old one stays as it was", async ({ page, data, shot }) => {
  const failed = failuresOf(page);
  await page.goto(`/project/${data.team.id}/home`);
  await expect(heading(page, "Home")).toBeVisible();
  const old = "# Old notes\r\n\r\n*  one\r\n*  two with **bold** and [a link](https://example.com)\r\n\r\n| a | b |\r\n|---|---|\r\n";
  const dashboard = await send(page, data.team.id, "POST", "dashboards/", { name: "Notes", tiles: [{ text: { body: old }, layouts: { sm: { x: 0, y: 0, w: 6, h: 5 } } }] });
  const bodies = async () => {
    const { tiles } = await (await page.request.get(`/api/projects/${data.team.id}/dashboards/${dashboard.id}/?basic=true`)).json();
    return tiles.map(({ text }: any) => text?.body);
  };
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await expect(heading(page, "Old notes", 2)).toBeVisible();

  // Opened and saved without a change, not even the breaks between lines differ.
  const edit = async () => {
    await page.getByRole("button", { name: /^Options of/ }).first().click();
    await page.getByRole("menuitem", { name: "Edit text" }).click();
  };
  const dialog = page.getByRole("dialog", { name: "Edit text" });
  await edit();
  const box = dialog.getByRole("textbox", { name: "Text" });
  await expect(box).toContainText("two with");
  await shot("text-tile-editor");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  await page.reload();
  await expect(heading(page, "Old notes", 2)).toBeVisible();
  expect(await bodies()).toEqual([old]);

  // A new one, typed and formatted with a button and with keys.
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: "Text" }).click();
  const make = page.getByRole("dialog", { name: "Add text" });
  await make.getByRole("textbox", { name: "Text" }).click();
  await page.keyboard.type("Goals");
  await make.getByRole("button", { name: "Heading 2" }).click();
  await page.keyboard.press("End");
  await page.keyboard.press("Enter");
  await page.keyboard.type("- grow");
  await page.keyboard.press("Enter");
  await page.keyboard.type("keep ");
  await page.keyboard.press("Control+b");
  // The word that stands for the bold text is selected, and typing replaces it.
  await page.keyboard.type("people");
  // The signs of the heading are out of sight while the cursor is elsewhere.
  await expect(make.locator(".cm-heading")).toHaveText("Goals");
  await expect(make.locator(".cm-bold")).toContainText("people");
  await make.getByRole("button", { name: "Add text" }).click();
  await expect(make).toHaveCount(0);
  await page.reload();
  await expect(heading(page, "Goals", 2)).toBeVisible();
  await expect(page.locator(".react-grid-item strong", { hasText: "people" })).toBeVisible();
  expect((await bodies()).at(-1)).toBe("## Goals\n- grow\n- keep **people**");
  expect(failed).toEqual([]);
});
