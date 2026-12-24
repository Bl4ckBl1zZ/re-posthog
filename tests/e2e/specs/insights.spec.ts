// Insights that are built in the editor on the real server, from events whose numbers are known.
import type { Locator, Page } from "@playwright/test";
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

const cellsOf = (rows: Locator) => rows.evaluateAll((rows) => rows.map((row) => [...row.children].map((cell) => cell.textContent?.trim() ?? "")));

/** Every row of the table below the chart, without its head. Use it only in `expect.poll`. */
const details = (page: Page) => cellsOf(page.getByRole("table", { name: /^Detailed results of/ }).locator("tbody > tr"));

/** The last days of each series, below the chart. Today is the last one. */
const days = async (page: Page, count = 8) => (await details(page)).map((row) => row.slice(-count));

/** Each column of the table in the chart that has one of the names, by row. */
async function columns(page: Page, ...names: string[]) {
  const [head = [], ...rows] = await cellsOf(page.getByRole("figure").getByRole("table").getByRole("row"));
  const places = names.map((name) => head.indexOf(name));
  return rows.map((row) => places.map((place) => row[place]));
}

/** A new insight is called what it asks for, until somebody writes a name. */
async function save(page: Page, name: string) {
  await page.getByRole("heading", { level: 1 }).getByRole("button").click();
  const box = page.getByRole("textbox", { name: "Name", exact: true });
  await box.fill(name);
  await box.press("Enter");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  // Saved, it is there to look at.
  await expect(page.getByRole("link", { name: "Edit", exact: true })).toBeVisible();
  await expect(page.getByRole("heading", { level: 1, name, exact: true })).toBeVisible();
}

const edit = (page: Page) => page.getByRole("link", { name: "Edit", exact: true }).click();
/** What a chart looks like. The button counts what is set. */
const options = (page: Page) => page.getByRole("button", { name: /^Options/ }).click();

test("a trend with several events as one series, and how it looks", async ({ page, data, shot }) => {
  await data.capture([
    at(3, "ann", "search"), at(3, "ann", "search"), at(3, "bob", "search"), at(2, "ann", "search"),
    at(2, "bob", "browse"), at(2, "bob", "browse"), at(1, "cid", "browse"),
    at(2, "ann", "pay", { amount: 700 }), at(1, "bob", "pay", { amount: 40 }), at(1, "bob", "pay", { amount: 60 }),
  ]);
  await build(page, data.team.id, "Trends");
  await pick(page, "search", "Event or action of A");
  // The last eight days, and today is the last one.
  await expect.poll(() => days(page)).toEqual([["0", "0", "0", "0", "3", "1", "0", "0"]]);

  await page.getByRole("button", { name: "More for A" }).click();
  await page.getByRole("menuitem", { name: "Combine with another event" }).click();
  await pick(page, "browse");
  await expect.poll(() => days(page)).toEqual([["0", "0", "0", "0", "3", "3", "1", "0"]]);
  await page.getByRole("combobox", { name: "Count of A", exact: true }).click();
  await page.getByRole("option", { name: "Unique persons", exact: true }).click();
  await expect.poll(() => days(page)).toEqual([["0", "0", "0", "0", "2", "2", "1", "0"]]);

  await page.getByRole("button", { name: "Add graph series" }).click();
  await pick(page, "pay");
  await page.getByRole("combobox", { name: "Count of B", exact: true }).click();
  await page.getByRole("option", { name: "Sum", exact: true }).click();
  await pick(page, "amount", "Number for B");
  await expect.poll(async () => (await days(page))[1]).toEqual(["0", "0", "0", "0", "0", "700", "100", "0"]);

  await options(page);
  const looks = page.getByRole("group", { name: "Look of each result" });
  await looks.getByRole("textbox").nth(0).fill("Visitors");
  await looks.getByRole("textbox").nth(1).fill("Income");
  await looks.getByRole("button", { name: "Colour of Income" }).click();
  await page.getByRole("menuitem", { name: "Green" }).click();
  await looks.getByRole("combobox", { name: "Axis of Income" }).click();
  await page.getByRole("option", { name: "Right", exact: true }).click();
  await page.getByRole("switch", { name: "Show values on series" }).click();
  await page.getByRole("switch", { name: "Show legend" }).click();
  await page.getByRole("combobox", { name: "Place of the legend" }).click();
  await page.getByRole("option", { name: "Right", exact: true }).click();
  await page.getByRole("tab", { name: "Axes" }).click();
  await page.getByRole("textbox", { name: "Name of the vertical axis" }).fill("People");
  await page.getByRole("tab", { name: "Lines" }).click();
  await page.getByRole("switch", { name: "Show trend lines" }).click();
  await page.getByRole("combobox", { name: "Style of the lines" }).click();
  await page.getByRole("option", { name: "Smooth", exact: true }).click();
  await page.keyboard.press("Escape");
  await save(page, "Search and pay");
  await page.reload();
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
  await expect.poll(async () => (await details(page)).map(([name, ...cells]) => [name, ...cells.slice(-4)])).toEqual([["Visitors", "2", "2", "1", "0"], ["Income", "0", "700", "100", "0"]]);
  await edit(page);
  await options(page);
  await expect(page.getByRole("switch", { name: "Show values on series" })).toBeChecked();
  await page.keyboard.press("Escape");

  // As PostHog stores it.
  const id = new URL(page.url()).pathname.split("/")[4];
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
      '{"series":1}': { assignmentBy: "value", label: "Income", color: "preset-7", yAxisPosition: "right" },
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
  await build(page, data.team.id, "Funnels");
  await pick(page, "search", "Event or action of 1");
  await page.getByRole("button", { name: "Add step" }).click();
  await pick(page, "browse");
  await page.getByRole("button", { name: "Add step" }).click();
  await pick(page, "pay");
  await expect(page.getByRole("figure")).toBeVisible();
  // One row for everybody. After the total come two columns of the first step, and six of each other one:
  // who went on, who did not, their share of all and of the step before, and two times.
  const counts = async () => (await details(page)).map(([, total, ...cells]) => [total, cells.slice(0, 2), cells.slice(2, 6), cells.slice(8, 12)]);
  const expected = [["25%", ["4", "100%"], ["2", "2", "50%", "50%"], ["1", "1", "25%", "50%"]]];
  await expect.poll(counts).toEqual(expected);
  await save(page, "Search to pay");
  await page.reload();
  await expect(page.getByRole("figure")).toBeVisible();
  await shot("insight-funnel");
  await expect.poll(counts).toEqual(expected);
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
  // The drawing has no table, so this looks at what it is drawn from: the last answer.
  let links: { source: string; target: string; value: number }[] = [];
  page.on("response", async (answer) => {
    if (!answer.url().includes("/query/")) return;
    const { results } = await answer.json().catch(() => ({}));
    if (Array.isArray(results) && results[0]?.source && results[0].target) links = results;
  });
  const write = (step: string) => step.replace("_", ". ").replace("https://shop.example.test", "");
  const steps = async () => links.map(({ source, target, value }) => [write(source), write(target), String(value)]).sort();
  await build(page, data.team.id, "Paths");
  await expect.poll(steps).toEqual([["1. /home", "2. /pricing", "2"], ["2. /pricing", "3. /signup", "1"]]);
  await page.getByRole("button", { name: "Paths end at: anything" }).click();
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type("/signup");
  await page.getByRole("option", { name: "https://shop.example.test/signup", exact: true }).first().click();
  await expect.poll(steps).toEqual([["1. /home", "2. /pricing", "1"], ["2. /pricing", "3. /signup", "1"]]);
  await save(page, "To the signup");
  await page.reload();
  await expect(page.getByRole("figure")).toContainText("/pricing");
  await shot("insight-paths");
  await expect.poll(steps).toEqual([["1. /home", "2. /pricing", "1"], ["2. /pricing", "3. /signup", "1"]]);
  await edit(page);
  await expect(page.getByRole("button", { name: "Paths end at: https://shop.example.test/signup" })).toBeVisible();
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
  // The button for alerts may ask for them before the chart does.
  const asked = page.waitForResponse((answer) => answer.url().includes(`/alerts/?insight=${insight.id}`));
  await page.goto(`/project/${data.team.id}/insights/${insight.short_id}/edit`);
  await expect(chart).toBeVisible();
  // It is drawn in one go.
  await expect(page.getByRole("table", { name: /^Detailed results of/ })).toBeVisible();
  const before = await chart.screenshot({ animations: "disabled" });
  await options(page);
  await page.getByRole("tab", { name: "Lines" }).click();
  await page.getByRole("switch", { name: "Show alert threshold lines" }).click();
  expect((await (await asked).json()).results).toHaveLength(1);
  await expect.poll(async () => (await chart.screenshot({ animations: "disabled" })).equals(before)).toBe(false);
  const lines = await chart.screenshot({ animations: "disabled" });
  await page.getByRole("switch", { name: "Show confidence intervals" }).click();
  await expect.poll(async () => (await chart.screenshot({ animations: "disabled" })).equals(lines)).toBe(false);
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("link", { name: "Edit", exact: true })).toBeVisible();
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

  const notes = page.getByRole("button", { name: /^\d+ annotations? on / });
  /** The mark has a number, and says after a click what it stands for. */
  const says = async (...texts: string[]) => {
    await expect(notes).toHaveAccessibleName(new RegExp(`^${texts.length} annotations on `));
    await notes.click();
    const list = page.getByRole("dialog", { name: /^Annotations of / });
    await expect(list.getByRole("listitem")).toHaveCount(texts.length);
    for (const text of texts) await expect(list.getByText(text, { exact: true })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(list).toHaveCount(0);
  };
  await page.goto(`/project/${data.team.id}/insights/${other.short_id}`);
  await says("Release", "Of the other");
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await says("Release", "Of the dashboard");
  await page.goto(`/project/${data.team.id}/insights/${insight.short_id}`);
  await says("Release", "Of the dashboard");
  await shot("insight-annotations");
  await edit(page);
  await options(page);
  await page.getByRole("switch", { name: "Show annotations" }).click();
  await expect(notes).toHaveCount(0);
});
