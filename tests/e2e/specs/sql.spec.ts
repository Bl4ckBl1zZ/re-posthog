// The SQL editor, saved SQL, the list of events and ingestion warnings on the real server.
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

const at = (team: number, sql: string) => `/project/${team}/sql?q=${encodeURIComponent(sql)}`;
const run = (page: Page) => page.getByRole("button", { name: "Run", exact: true }).click();

const showChart = (page: Page) => page.getByRole("tab", { name: "Visualization", exact: true }).click();

const DAILY = `SELECT toDate(timestamp) AS day, properties.$browser AS browser, count() AS events
FROM events
WHERE timestamp > now() - INTERVAL 30 DAY
GROUP BY day, browser
ORDER BY day`;

test("SQL with suggestions, mistakes and rows", async ({ page, data, shot }) => {
  await data.shop(8);
  await page.goto(`/project/${data.team.id}/sql`);
  const editor = page.getByRole("textbox", { name: "SQL" });
  await editor.click();
  await page.keyboard.type("SELECT distin");
  await page.getByRole("option", { name: /distinct_id/ }).first().click();
  await expect(editor).toContainText("SELECT distinct_id");
  await page.keyboard.type(", evnt FROM events");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Line 1, column 21" })).toBeVisible();
  await expect(page.getByText(/There is no column `evnt`/)).toBeVisible();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type("SELECT event, count() AS total FROM events GROUP BY event ORDER BY total DESC");
  await page.keyboard.press("Escape");
  await page.keyboard.press("ControlOrMeta+Enter");
  await expect(page.getByRole("cell", { name: "$pageview" })).toBeVisible();
  await expect(page.getByText("No mistakes found.")).toBeVisible();
  await page.getByRole("button", { name: "events", exact: true }).click();
  await page.getByRole("button", { name: /^properties/ }).first().click();
  await expect(page.getByRole("button", { name: /^\$browser/ }).first()).toBeVisible();
  await shot("sql");
});

test("a slow query can be stopped", async ({ page, data }) => {
  const slow = "SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a) x CROSS JOIN (SELECT arrayJoin(range(1000000)) AS b) y WHERE cityHash64(a, b) = 1";
  await page.goto(at(data.team.id, slow));
  await run(page);
  await page.getByRole("button", { name: "Cancel", exact: true }).first().click();
  await expect(page.getByText("The query was stopped before it was done.")).toBeVisible();
});

test("a chart is saved, opened again and shown as an insight", async ({ page, data, shot }) => {
  await data.shop();
  const team = data.team.id;
  await page.goto(at(team, DAILY));
  await run(page);
  await showChart(page);
  await page.getByRole("combobox", { name: "Show as" }).click();
  await page.getByRole("option", { name: "Line chart", exact: true }).click();
  await expect(page.getByRole("combobox", { name: "Series breakdown" })).toHaveText("browser");
  await shot("sql-chart");
  await page.getByRole("button", { name: "Save as", exact: true }).click();
  await page.getByRole("menuitem", { name: "Insight" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Events by browser");
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await expect(page).toHaveURL(/\/insights\/\w+/);

  await page.goto(`/project/${team}/insights`);
  await page.getByRole("link", { name: "Events by browser" }).click();
  await expect(page.getByRole("button", { name: "Firefox" }).or(page.getByText("Firefox")).first()).toBeVisible();
  await expect(page.getByRole("figure", { name: "Events by browser" }).locator("canvas").first()).toBeVisible();
  await shot("sql-insight");

  // Another browser has no tab of it.
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await page.getByRole("link", { name: "Edit", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "SQL" })).toContainText("INTERVAL 30 DAY");
  await run(page);
  await showChart(page);
  await expect(page.getByRole("combobox", { name: "Show as" })).toHaveText("Line chart");
  await expect(page.getByRole("status").filter({ hasText: /^\d+ rows?/ })).toBeVisible();
  await page.getByRole("combobox", { name: "Show as" }).click();
  await page.getByRole("option", { name: "Bar chart", exact: true }).click();
  await page.getByRole("button", { name: "Update insight" }).click();
  await expect(page.getByText("Insight updated")).toBeVisible();
  await expect(page.getByRole("button", { name: "Update insight" })).toBeDisabled();
});

test("a variable is defined, used and saved", async ({ page, data }) => {
  await data.shop(8);
  await page.goto(`/project/${data.team.id}/sql`);
  await page.getByRole("textbox", { name: "SQL" }).click();
  await page.keyboard.type("SELECT count() AS total FROM events WHERE event = ");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: /^Variables/ }).click();
  await page.getByRole("button", { name: "New variable" }).click();
  await page.getByRole("menuitem", { name: "String" }).click();
  const dialog = page.getByRole("dialog", { name: "New String variable" });
  await dialog.getByLabel("Name", { exact: true }).fill("Which event");
  await dialog.getByLabel("Default value").fill("$pageview");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("textbox", { name: "SQL" })).toContainText("{variables.which_event}");
  await page.keyboard.press("Escape");
  await run(page);
  await expect(page.getByRole("cell", { name: /^[1-9]\d*$/ }).last()).toBeVisible();
  await page.getByRole("button", { name: /^Variables/ }).click();
  await page.getByRole("button", { name: /^Which event/ }).click();
  await expect(page.getByLabel("Which event", { exact: true })).toHaveValue("$pageview");
  await page.getByLabel("Which event", { exact: true }).fill("nothing");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("cell", { name: "0", exact: true })).toBeVisible();
});

test("filters stand for {filters}", async ({ page, data }) => {
  await data.capture([
    { event: "a", distinct_id: "ann", properties: { $browser: "Chrome" } },
    { event: "a", distinct_id: "ann", properties: { $browser: "Firefox" }, timestamp: new Date(Date.now() - 20 * 86_400_000) },
  ]);
  await page.goto(at(data.team.id, "SELECT count() AS total FROM events WHERE {filters}"));
  await run(page);
  await expect(page.getByRole("cell", { name: "2", exact: true })).toBeVisible();
  // A change of the filters runs the query again by itself.
  await page.getByRole("button", { name: /^Filters/ }).click();
  await page.getByRole("button", { name: "Date range: All time" }).click();
  await page.getByRole("button", { name: "Last 7 days", exact: true }).click();
  await expect(page.getByRole("cell", { name: "1", exact: true })).toBeVisible();
});

test("events are found, filtered, sorted and shown", async ({ page, data, shot }) => {
  await data.shop(16);
  const team = data.team.id;
  await page.goto(`/project/${team}/activity/explore?date_from=all`);
  // The properties of persons are stored a moment after the events.
  await expect(async () => {
    await page.reload();
    await expect(page.getByRole("cell", { name: /Shopper \d+/ }).first()).toBeVisible({ timeout: 1000 });
  }).toPass();
  await shot("events");
  await page.getByRole("combobox", { name: "Event or action" }).click();
  await page.getByRole("option", { name: "order completed" }).click();
  await expect(page.getByRole("cell", { name: "Pageview" })).toHaveCount(0);
  await expect(page.getByText(/^13 events/).first()).toBeVisible();
  await page.getByRole("columnheader", { name: "Person" }).getByRole("button").first().click();
  await page.getByRole("menuitem", { name: "Sort ascending" }).click();
  await expect(page.getByRole("row").nth(1)).toContainText("Shopper 0");
  await page.getByRole("row").nth(1).getByRole("button", { name: "Show more" }).click();
  await expect(page.getByRole("table", { name: "Properties of the event" })).toContainText("total");
  await shot("event");

  // A link to one event opens it in a panel, with its person.
  const order = (await data.api.events(data.team)).find(({ event }) => event === "order completed")!;
  const at = new Date(`${order.timestamp.replace(" ", "T")}Z`).toISOString();
  await page.goto(`/project/${team}/activity/explore?open=${encodeURIComponent(`${at}|${order.uuid}`)}`);
  const panel = page.getByRole("dialog", { name: "order completed" });
  await expect(panel.getByRole("table", { name: "Properties of the event" })).toContainText("total");
  await panel.getByRole("tab", { name: "Person" }).click();
  await expect(panel).toContainText("plan");
  await page.reload();
  await expect(page.getByRole("dialog", { name: "order completed" })).toBeVisible();
});

test("today has the events of today", async ({ page, data }) => {
  await data.capture([{ event: "now", distinct_id: "ann" }]);
  await page.goto(`/project/${data.team.id}/activity/explore?date_from=dStart`);
  await expect(page.getByRole("cell", { name: "now", exact: true })).toBeVisible();
});

test("events of an action", async ({ page, data }) => {
  await data.capture([{ event: "bought", distinct_id: "ann" }, { event: "looked", distinct_id: "ann" }]);
  const answer = await page.request.post(`/api/projects/${data.team.id}/actions/`, {
    data: { name: "Checkout", steps: [{ event: "bought" }] },
    headers: { origin: new URL(data.api.url).origin },
  });
  expect(answer.status(), await answer.text()).toBe(201);
  await page.goto(`/project/${data.team.id}/activity/explore`);
  await page.getByRole("combobox", { name: "Event or action" }).click();
  await page.getByRole("option", { name: "Checkout" }).click();
  await expect(page.getByText(/^1 event\b/).first()).toBeVisible();
  await expect(page.getByRole("cell", { name: "bought" })).toBeVisible();
});

test("a refused merge is explained", async ({ page, data, shot }) => {
  await data.capture([{ event: "$identify", distinct_id: "ann", properties: { $anon_distinct_id: "null" } }]);
  await page.goto(`/project/${data.team.id}/data-management/ingestion-warnings`);
  const warning = page.getByRole("row", { name: /Merge refused: this is no real ID/ });
  await expect(async () => {
    await page.reload();
    await expect(warning).toBeVisible({ timeout: 1000 });
  }).toPass();
  await warning.getByRole("button", { name: "Show details" }).click();
  await expect(page.getByRole("heading", { name: "Last example" })).toBeVisible();
  await shot("ingestion-warnings");
  await page.getByRole("link", { name: "Open event" }).click();
  await expect(page.getByRole("dialog", { name: "Identify" })).toBeVisible();
});

/** How many points of the chart have a colour. */
const pointsOf = (page: Page, hex: string, chart = 0) =>
  page
    .getByRole("figure")
    .nth(chart)
    .locator("canvas")
    .evaluate((canvas: HTMLCanvasElement, hex) => {
      const { data } = canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height);
      const [r, g, b] = [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
      let found = 0;
      for (let at = 0; at < data.length; at += 4) if (data[at] === r && data[at + 1] === g && data[at + 2] === b && data[at + 3] === 255) found++;
      return found;
    }, hex);

test("a copied insight keeps its axes, colours, names, numbers and rules", async ({ page, data, shot }) => {
  const team = data.team.id;
  const noon = new Date();
  noon.setUTCHours(12, 0, 0, 0);
  const paid = [[3, 1000], [3, 500], [2, 250], [1, 4000], [1, 1000], [1, 1000]] as const;
  await data.capture(paid.map(([days, amount], n) => ({ event: "paid", distinct_id: `p${n}`, properties: { amount }, timestamp: new Date(noon.getTime() - days * 86_400_000) })));
  await page.goto(`/project/${team}/home`);
  const send = async (path: string, body: unknown) => {
    const answer = await page.request.post(`/api/projects/${team}/${path}`, { data: body, headers: { origin: new URL(page.url()).origin } });
    expect(answer.status(), await answer.text()).toBe(201);
    return await answer.json();
  };
  const source = {
    kind: "HogQLQuery",
    query: "SELECT toDate(timestamp) AS day, count() AS orders, sum(toFloat(properties.amount)) AS income FROM events WHERE event = 'paid' GROUP BY day ORDER BY day",
  };
  // As PostHog stores them.
  const chart = await send("insights/", {
    name: "Orders and income",
    saved: true,
    query: {
      kind: "DataVisualizationNode",
      source,
      display: "ActionsBar",
      chartSettings: {
        xAxis: { column: "day" },
        yAxis: [
          { column: "orders", settings: { formatting: { prefix: "", suffix: "" }, display: { color: "#8d4887", label: "Orders", displayType: "auto", yAxisPosition: "left", trendLine: false } } },
          { column: "income", settings: { formatting: { prefix: "$", suffix: "", style: "number", decimalPlaces: 2 }, display: { color: "#0a7a5a", label: "Income", displayType: "line", yAxisPosition: "right", trendLine: false } } },
        ],
        leftYAxisSettings: { scale: "linear", startAtZero: true, label: "Count" },
        rightYAxisSettings: { scale: "logarithmic", showGridLines: false },
        goalLines: [{ label: "Plan", value: 4 }],
      },
    },
  });
  const rule = (id: string, templateId: string, input: string, color: string, code: number) => ({
    id, templateId, columnName: "income", input, color, colorMode: "light", bytecode: ["_H", 1, 32, "input", 1, 1, 32, "value", 1, 1, code, 38],
  });
  const table = await send("insights/", {
    name: "Income by day",
    saved: true,
    query: {
      kind: "DataVisualizationNode",
      source,
      display: "ActionsTable",
      tableSettings: {
        columns: [{ column: "day", settings: { formatting: {} } }, { column: "income", settings: { formatting: { prefix: "$", style: "number" }, display: { label: "Money" } } }],
        conditionalFormatting: [rule("a", "greater_than", "5000", "#c1fba4", 13), rule("b", "less_than", "1000", "#ffadad", 15)],
      },
    },
  });

  await page.goto(`/project/${team}/insights/${chart.short_id}`);
  await expect(page.getByText("Income", { exact: true }).first()).toBeVisible();
  await expect.poll(() => pointsOf(page, "#8d4887")).toBeGreaterThan(1000);
  // The line over the bars is much smaller than bars would be.
  await expect.poll(() => pointsOf(page, "#0a7a5a")).toBeGreaterThan(50);
  expect(await pointsOf(page, "#0a7a5a")).toBeLessThan(5000);
  await shot("sql-looks-chart");
  // The last of the three days, with the numbers as the insight writes them.
  const box = (await page.getByRole("figure").locator("canvas").first().boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.8, box.y + box.height / 2);
  await expect(page.getByText("$6,000.00").first()).toBeVisible();

  const colored = async () => {
    const cell = (name: string) => page.getByRole("cell", { name, exact: true });
    await expect(page.getByRole("columnheader", { name: "Money" })).toBeVisible();
    await expect(cell("$6,000")).toHaveCSS("background-color", "rgb(193, 251, 164)");
    await expect(cell("$250")).toHaveCSS("background-color", "rgb(255, 173, 173)");
    expect(await cell("$1,500").evaluate((one) => getComputedStyle(one).backgroundColor)).not.toMatch(/193|173/);
  };
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto(`/project/${team}/insights/${table.short_id}`);
  await colored();
  await shot("sql-looks-table");

  const board = await send("dashboards/", {
    name: "Money",
    tiles: [chart, table].map(({ id }, index) => ({ insight: id, layouts: { sm: { x: index * 6, y: 0, w: 6, h: 5 } } })),
  });
  await page.goto(`/project/${team}/dashboard/${board.id}`);
  await colored();
  await expect.poll(() => pointsOf(page, "#8d4887")).toBeGreaterThan(300);
  await shot("sql-looks-dashboard");

  // The editor shows the same, and saves a change next to what was there.
  await page.goto(`/project/${team}/sql?insight=${chart.short_id}`);
  await run(page);
  await showChart(page);
  await expect.poll(() => pointsOf(page, "#8d4887")).toBeGreaterThan(300);
  const settings = page.getByRole("complementary", { name: "Visualization settings" });
  await settings.getByRole("tab", { name: "Display" }).click();
  await settings.locator("summary", { hasText: "Right Y-axis" }).click();
  await expect(settings.getByRole("combobox", { name: "Scale of the Right Y-axis" })).toHaveText("Logarithmic");
  await settings.getByRole("tab", { name: "Series" }).click();
  // One for each series.
  for (const at of [0, 1]) await settings.locator("summary", { hasText: "Format and display" }).nth(at).click();
  await expect(settings.getByRole("combobox", { name: "Y-axis position of income" })).toHaveText("Right");
  await expect(settings.getByRole("combobox", { name: "Display type of income" })).toHaveText("Line");
  await settings.getByLabel("Label of orders", { exact: true }).fill("Sales");
  await shot("sql-looks-editor");
  await page.getByRole("button", { name: "Update insight" }).click();
  await expect(page.getByText("Insight updated")).toBeVisible();
  const stored = await (await page.request.get(`/api/projects/${team}/insights/${chart.id}/`)).json();
  expect(stored.query.chartSettings).toMatchObject({
    yAxis: [{ column: "orders", settings: { display: { color: "#8d4887", label: "Sales" } } }, chart.query.chartSettings.yAxis[1]],
    leftYAxisSettings: { label: "Count" },
    rightYAxisSettings: { scale: "logarithmic" },
    goalLines: [{ label: "Plan", value: 4 }],
  });

  await page.goto(`/project/${team}/sql?insight=${table.short_id}`);
  await run(page);
  await colored();
  await showChart(page);
  await settings.getByRole("tab", { name: "Conditional formatting" }).click();
  await settings.getByLabel("Value of rule 2").fill("2000");
  await expect(page.getByRole("cell", { name: "$1,500", exact: true })).toHaveCSS("background-color", "rgb(255, 173, 173)");
});
