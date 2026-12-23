// Insights that are built in the editor on the real server, from events whose numbers are known.
import type { Page } from "@playwright/test";
import type { NewEvent } from "../fixtures.ts";
import { expect, test } from "../watched.ts";

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

/** An event at noon, so many days ago. */
function at(days: number, person: string, event: string, properties: Record<string, unknown> = {}, minutes = 0): NewEvent {
  const noon = new Date();
  noon.setUTCHours(12, 0, 0, 0);
  return { event, distinct_id: person, timestamp: new Date(noon.getTime() - days * DAY + minutes * MINUTE), properties };
}

async function build(page: Page, team: number, kind: string) {
  await page.goto(`/project/${team}/insights/new`);
  await page.getByRole("button", { name: kind, exact: true }).click();
}

/** Chooses an event in the list that is open or that `box` opens. */
async function pick(page: Page, event: string, box?: string) {
  if (box) await page.getByRole("combobox", { name: box, exact: true }).click();
  // The box for searching opens with the list.
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type(event);
  await page.getByRole("option", { name: event, exact: true }).click();
}

/**
 * The table of the numbers in the chart, with its column names first. A new chart shows no table, also
 * after a query that was not finished, so this opens it again. Use it only in `expect.poll`.
 */
async function numbers(page: Page) {
  const figure = page.getByRole("figure");
  const closed = figure.getByRole("button", { name: "Table", exact: true, pressed: false });
  // It may go away at the same moment.
  if (await closed.isVisible()) await closed.click({ timeout: 1000 }).catch(() => undefined);
  const rows = figure.getByRole("table").getByRole("row");
  return rows.evaluateAll((rows) => rows.map((row) => [...row.children].map((cell) => cell.textContent?.trim() ?? "")));
}

/** Each column that has one of the names, by row. */
async function columns(page: Page, ...names: string[]) {
  const [head = [], ...rows] = await numbers(page);
  const places = names.map((name) => head.indexOf(name));
  return rows.map((row) => places.map((place) => row[place]));
}

async function save(page: Page, name: string) {
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill(name);
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name, exact: true })).toBeVisible();
}

test("a trend with several events as one series, and how it looks", async ({ page, data, shot }) => {
  await data.capture([
    at(3, "ann", "search"), at(3, "ann", "search"), at(3, "bob", "search"), at(2, "ann", "search"),
    at(2, "bob", "browse"), at(2, "bob", "browse"), at(1, "cid", "browse"),
    at(2, "ann", "pay", { amount: 700 }), at(1, "bob", "pay", { amount: 40 }), at(1, "bob", "pay", { amount: 60 }),
  ]);
  await build(page, data.team.id, "Trends");
  await pick(page, "search", "Event or action of A");
  // The last eight days, and today is the last one.
  await expect.poll(() => columns(page, "search")).toEqual([0, 0, 0, 0, 3, 1, 0, 0].map((value) => [String(value)]));

  await page.getByRole("button", { name: "More for A" }).click();
  await page.getByRole("menuitem", { name: "Combine with another event" }).click();
  await pick(page, "browse");
  await expect.poll(async () => (await numbers(page)).slice(1).map((row) => row.at(-1))).toEqual(["0", "0", "0", "0", "3", "3", "1", "0"]);
  await page.getByRole("combobox", { name: "Count of A", exact: true }).click();
  await page.getByRole("option", { name: "Unique persons", exact: true }).click();
  await expect.poll(async () => (await numbers(page)).slice(1).map((row) => row.at(-1))).toEqual(["0", "0", "0", "0", "2", "2", "1", "0"]);

  await page.getByRole("button", { name: "Add series" }).click();
  await pick(page, "pay");
  await page.getByRole("combobox", { name: "Count of B", exact: true }).click();
  await page.getByRole("option", { name: "Sum", exact: true }).click();
  await pick(page, "amount", "Number for B");
  await expect.poll(async () => (await numbers(page)).slice(1).map((row) => row.at(-1))).toEqual(["0", "0", "0", "0", "0", "700", "100", "0"]);

  const looks = page.getByRole("group", { name: "Look of each result" });
  await looks.getByRole("textbox").nth(0).fill("Visitors");
  await looks.getByRole("textbox").nth(1).fill("Income");
  await looks.getByRole("button", { name: "Colour of Income" }).click();
  await page.getByRole("menuitem", { name: "Green" }).click();
  await looks.getByRole("combobox", { name: "Axis of Income" }).click();
  await page.getByRole("option", { name: "Right", exact: true }).click();
  await page.getByRole("switch", { name: "Show values on the chart" }).click();
  await page.getByRole("button", { name: "More looks" }).click();
  await page.getByRole("switch", { name: "Show trend lines" }).click();
  await page.getByRole("textbox", { name: "Name of the vertical axis" }).fill("People");
  await page.getByRole("combobox", { name: "Place of the legend" }).click();
  await page.getByRole("option", { name: "Right", exact: true }).click();
  await page.getByRole("switch", { name: "Smooth lines" }).click();
  await save(page, "Search and pay");
  await page.reload();
  await expect(page.getByRole("switch", { name: "Show values on the chart" })).toBeChecked();
  // Beside the drawing, or below it on a phone.
  const place = async () => {
    const [legend, chart] = await Promise.all([page.getByRole("list", { name: "Series" }).boundingBox(), page.getByRole("figure").locator("canvas").boundingBox()]);
    if (!legend || !chart) return "missing";
    return legend.x >= chart.x + chart.width ? "beside" : legend.y >= chart.y + chart.height ? "below" : "over";
  };
  const screen = page.viewportSize()!;
  await expect.poll(place).toBe("beside");
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(place).toBe("below");
  await page.setViewportSize(screen);
  await expect.poll(place).toBe("beside");
  await shot("insight-trend");
  await expect.poll(async () => (await columns(page, "Visitors", "Income")).slice(4)).toEqual([["2", "0"], ["2", "700"], ["1", "100"], ["0", "0"]]);

  // As PostHog stores it.
  const id = page.url().split("/").at(-1)?.split("?")[0];
  const stored = await (await page.request.get(`/api/projects/${data.team.id}/insights/${id}/`)).json();
  expect(stored.query.source.series[0]).toMatchObject({ kind: "GroupNode", operator: "OR", math: "dau", nodes: [{ event: "search" }, { event: "browse" }] });
  expect(stored.query.source.trendsFilter).toMatchObject({
    showValuesOnSeries: true,
    showTrendLines: true,
    yAxisLabel: "People",
    showLegend: true,
    legendPosition: "right",
    chartStyle: { curve: "smooth" },
    resultCustomizations: {
      '{"series":0}': { assignmentBy: "value", label: "Visitors" },
      '{"series":1}': { assignmentBy: "value", label: "Income", color: "preset-6", yAxisPosition: "right" },
    },
  });
});

test("a funnel", async ({ page, data, shot }) => {
  await data.capture([
    at(3, "ann", "search"), at(2, "ann", "browse"), at(1, "ann", "pay"),
    at(3, "bob", "search"), at(2, "bob", "browse"),
    at(3, "cid", "search"),
    // Not in this order, and not from the start.
    at(3, "dan", "browse"), at(2, "dan", "search"),
    at(1, "eve", "pay"),
  ]);
  await build(page, data.team.id, "Funnel");
  await pick(page, "search", "Event or action of 1");
  await page.getByRole("button", { name: "Add step" }).click();
  await pick(page, "browse");
  await page.getByRole("button", { name: "Add step" }).click();
  await pick(page, "pay");
  await expect(page.getByRole("figure")).toBeVisible();
  const counts = async () => (await numbers(page)).slice(1).map((row) => row.slice(0, 4));
  await expect.poll(counts).toEqual([
    ["1. search", "4", "100%", "100%"],
    ["2. browse", "2", "50%", "50%"],
    ["3. pay", "1", "25%", "50%"],
  ]);
  await save(page, "Search to pay");
  await page.reload();
  await expect(page.getByRole("figure")).toBeVisible();
  await shot("insight-funnel");
  await expect.poll(async () => (await counts()).map((row) => row[1])).toEqual(["4", "2", "1"]);
});

test("a retention", async ({ page, data, shot }) => {
  await data.capture([
    at(3, "ann", "search"), at(2, "ann", "browse"), at(1, "ann", "browse"),
    at(3, "bob", "search"), at(1, "bob", "browse"),
    at(2, "cid", "search"), at(1, "cid", "browse"),
    at(2, "eve", "browse"),
  ]);
  await build(page, data.team.id, "Retention");
  await pick(page, "search", "First event");
  await pick(page, "browse", "Event of coming back");
  await expect(page.getByRole("figure")).toBeVisible();
  // Size, and how many came back one and two days later. A star stands for a day that is not over.
  const cohorts = async () => (await columns(page, "Size", "Day 1", "Day 2")).filter(([size]) => /^[1-9]\d*$/.test(size));
  const expected = [["2", "50.0%", "100.0%"], ["1", "100.0%", "0.0%*"]];
  await expect.poll(cohorts).toEqual(expected);
  await save(page, "Search again");
  await page.reload();
  await expect.poll(cohorts).toEqual(expected);
  await shot("insight-retention");
});

test("paths", async ({ page, data, shot }) => {
  const view = (person: string, path: string, minutes: number) =>
    at(1, person, "$pageview", { $current_url: `https://shop.example.test${path}`, $pathname: path, $session_id: `0197c5a0-0000-7000-8000-0000000000${person.charCodeAt(0)}` }, minutes);
  await data.capture([
    view("ann", "/home", 0), view("ann", "/pricing", 1), view("ann", "/signup", 2),
    view("bob", "/home", 0), view("bob", "/pricing", 1),
    view("cid", "/home", 0),
  ]);
  await build(page, data.team.id, "Paths");
  const steps = async () => (await numbers(page)).slice(1).map((row) => row.slice(0, 3).map((cell) => cell.replace("https://shop.example.test", ""))).sort();
  await expect.poll(steps).toEqual([["1. /home", "2. /pricing", "2"], ["2. /pricing", "3. /signup", "1"]]);
  await page.getByRole("textbox", { name: "End at" }).fill("https://shop.example.test/signup");
  await expect.poll(steps).toEqual([["1. /home", "2. /pricing", "1"], ["2. /pricing", "3. /signup", "1"]]);
  await save(page, "To the signup");
  await page.reload();
  await expect(page.getByRole("textbox", { name: "End at" })).toHaveValue("https://shop.example.test/signup");
  await expect(page.getByRole("figure")).toBeVisible();
  await shot("insight-paths");
  await expect.poll(steps).toEqual([["1. /home", "2. /pricing", "1"], ["2. /pricing", "3. /signup", "1"]]);
});

test("the limits of its alerts are lines in a trend, on its page and on a dashboard", async ({ page, data, shot }) => {
  await data.capture([at(3, "ann", "search"), at(2, "ann", "search"), at(2, "bob", "search"), at(1, "ann", "search")]);
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const api = `/api/projects/${data.team.id}`;
  const post = async (path: string, body: object) => {
    const answer = await page.request.post(`${api}/${path}`, { headers, data: body });
    expect(answer.status(), await answer.text()).toBe(201);
    return answer.json();
  };
  const source = { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "search" }], dateRange: { date_from: "-7d" }, trendsFilter: { display: "ActionsLineGraph" } };
  const dashboard = await post("dashboards/", { name: "Watched" });
  const insight = await post("insights/", { name: "Searches", saved: true, query: { kind: "InsightVizNode", source }, dashboards: [dashboard.id] });
  await post("alerts/", {
    insight: insight.id,
    name: "Many searches",
    subscribed_users: [],
    condition: { type: "absolute_value" },
    threshold: { configuration: { type: "absolute", bounds: { lower: 1, upper: 8 } } },
    config: { type: "TrendsAlertConfig", series_index: 0 },
    calculation_interval: "daily",
  });
  const chart = page.getByRole("figure").locator("canvas").first();
  await page.goto(`/project/${data.team.id}/insights/${insight.short_id}`);
  await expect(chart).toBeVisible();
  const before = await chart.screenshot({ animations: "disabled" });
  const asked = page.waitForResponse((answer) => answer.url().includes(`/alerts/?insight=${insight.id}`));
  await page.getByRole("button", { name: "More looks" }).click();
  await page.getByRole("switch", { name: "Show the limits of its alerts" }).click();
  expect((await (await asked).json()).results).toHaveLength(1);
  await expect.poll(async () => (await chart.screenshot({ animations: "disabled" })).equals(before)).toBe(false);
  const lines = await chart.screenshot({ animations: "disabled" });
  await page.getByRole("switch", { name: "Show confidence bands" }).click();
  await expect.poll(async () => (await chart.screenshot({ animations: "disabled" })).equals(lines)).toBe(false);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
  await shot("insight-alert-lines");

  await page.setViewportSize({ width: 1440, height: 900 });
  const again = page.waitForResponse((answer) => answer.url().includes(`/alerts/?insight=${insight.id}`));
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await again;
  await expect(chart).toBeVisible();
  // The tile finds its size a moment later. Then all of the chart is in it.
  const over = () => page.getByRole("figure").first().evaluate((figure) => figure.querySelector("canvas")!.getBoundingClientRect().right - figure.getBoundingClientRect().right);
  await expect.poll(over).toBeLessThanOrEqual(1);
  await shot("dashboard-alert-lines", { phone: false });
});

test("annotations are on the charts of the insight and of its dashboard", async ({ page, data, shot }) => {
  await data.capture([at(3, "ann", "search"), at(2, "ann", "search"), at(1, "ann", "search")]);
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const post = async (path: string, body: object) => {
    const answer = await page.request.post(`/api/projects/${data.team.id}/${path}`, { headers, data: body });
    expect(answer.status(), await answer.text()).toBe(201);
    return answer.json();
  };
  const source = { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "search" }], dateRange: { date_from: "-7d" }, trendsFilter: { display: "ActionsLineGraph" } };
  const query = { kind: "InsightVizNode", source };
  const dashboard = await post("dashboards/", { name: "Noted" });
  const insight = await post("insights/", { name: "Searches", saved: true, query, dashboards: [dashboard.id] });
  const other = await post("insights/", { name: "Other searches", saved: true, query });
  const date_marker = new Date(Date.now() - 2 * 86_400_000).toISOString();
  await post("annotations/", { content: "Release", date_marker, scope: "project" });
  await post("annotations/", { content: "Of the dashboard", date_marker, scope: "dashboard", dashboard_id: dashboard.id });
  await post("annotations/", { content: "Of the other", date_marker, scope: "dashboard_item", dashboard_item: other.id });

  const notes = page.getByRole("button", { name: /^Note, / });
  await page.goto(`/project/${data.team.id}/insights/${other.short_id}`);
  await expect(notes).toHaveAccessibleName(/: (Release; Of the other|Of the other; Release)$/);
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await expect(notes).toHaveAccessibleName(/: (Release; Of the dashboard|Of the dashboard; Release)$/);
  await page.goto(`/project/${data.team.id}/insights/${insight.short_id}`);
  await expect(notes).toHaveAccessibleName(/: (Release; Of the dashboard|Of the dashboard; Release)$/);
  await shot("insight-annotations");
  await page.getByRole("button", { name: "More looks" }).click();
  await page.getByRole("switch", { name: "Show annotations" }).click();
  await expect(notes).toHaveCount(0);
});
