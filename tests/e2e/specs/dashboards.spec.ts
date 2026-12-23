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
  await page.getByRole("radio", { name: "Website traffic" }).click();
  await page.getByRole("button", { name: "Create dashboard" }).click();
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
  await page.getByRole("button", { name: "Save for everybody" }).click();
  await expect(page.getByRole("button", { name: "Save for everybody" })).toHaveCount(0);
  await page.reload();
  await expect(page.getByRole("button", { name: "Filters (1)" })).toBeVisible();

  // The people behind the number are those that the dashboard counts.
  await page.getByRole("button", { name: /^10/ }).first().click();
  const people = page.getByRole("dialog").getByRole("listitem");
  await expect(people).toHaveCount(10);
  await expect(page.getByRole("dialog")).toContainText("Shopper 4");
  await expect(page.getByRole("dialog")).not.toContainText("Shopper 5");
  await shot("dashboard-people", { phone: false });
  await page.getByRole("dialog").getByRole("button", { name: "Close" }).click();

  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: "Text" }).click();
  await page.getByLabel("Text", { exact: true }).fill("## Goals");
  await page.getByRole("button", { name: "Add text" }).click();
  await expect(heading(page, "Goals", 2)).toBeVisible();
  await page.getByRole("button", { name: "Arrange" }).click();
  await page.getByRole("button", { name: "Options of Visitors" }).click();
  await page.getByRole("menuitem", { name: "Taller" }).click();
  await page.getByRole("button", { name: "Save layout" }).click();
  await expect(page.getByRole("button", { name: "Arrange" })).toBeVisible();
  const saved = await (await page.request.get(`/api/projects/${data.team.id}/dashboards/${dashboard.id}/?basic=true`)).json();
  expect(saved.tiles.find((tile: any) => tile.insight?.name === "Visitors").layouts.sm.h).toBe(5);
  await page.reload();
  await expect(heading(page, "Goals", 2)).toBeVisible();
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

  await page.reload();
  await page.getByRole("button", { name: "Share", exact: true }).click();
  await page.getByRole("switch", { name: "Share with a link" }).click();
  await expect(page.getByText(/\/shared\/\w+$/)).toHaveCount(0);
  await visitor.reload();
  await expect(heading(visitor, "This link does not work")).toBeVisible();
  await visitor.context().close();
});

test("the home page and the search", async ({ page, data, shot }) => {
  await data.shop(12);
  const { dashboard } = await make(page, data.team.id);
  const failed = failuresOf(page);
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await page.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Show on the home page" }).click();
  await expect(page.getByText("This dashboard is now on the home page")).toBeVisible();
  await page.goto(`/project/${data.team.id}`);
  await expect(heading(page, "Shop today", 2)).toBeVisible();
  await expect(page.getByRole("cell", { name: "Firefox" })).toBeVisible();
  await shot("home");
  await page.keyboard.press("Control+K");
  await page.getByRole("combobox", { name: /Search/ }).fill("visit");
  await page.getByRole("option", { name: "Visitors" }).click();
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
  await page.getByRole("button", { name: "Arrange" }).click();
  await page.getByRole("button", { name: "Options of Visitors" }).click();
  await page.getByRole("menuitem", { name: "Taller" }).click();
  await page.getByRole("button", { name: "Save layout" }).click();
  await expect(page.getByRole("button", { name: "Arrange" })).toBeVisible();
  const saved = await (await page.request.get(`/api/projects/${team}/dashboards/${board.id}/?basic=true`)).json();
  expect(saved.tiles.find((tile: any) => tile.insight?.name === "Buyers").layouts.sm.y).toBe(6);

  await page.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Show groups as tabs" }).click();
  await expect(page.getByRole("tab")).toHaveText(["Traffic", "Money", "Other tiles"]);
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
