// The SQL editor, saved SQL, the list of events and ingestion warnings on the real server.
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

const at = (team: number, sql: string) => `/project/${team}/sql?q=${encodeURIComponent(sql)}`;
const run = (page: Page) => page.getByRole("button", { name: "Run", exact: true }).click();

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
  await page.getByRole("button", { name: "Show what is in events" }).click();
  await page.getByRole("button", { name: "Show what is in properties" }).click();
  await expect(page.getByRole("button", { name: /^\$browser/ })).toBeVisible();
  await shot("sql");
});

test("a slow query can be stopped", async ({ page, data }) => {
  const slow = "SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a) x CROSS JOIN (SELECT arrayJoin(range(1000000)) AS b) y WHERE cityHash64(a, b) = 1";
  await page.goto(at(data.team.id, slow));
  await run(page);
  await page.getByRole("button", { name: "Stop", exact: true }).first().click();
  await expect(page.getByText("The query was stopped before it was done.")).toBeVisible();
});

test("a chart is saved, opened again and shown as an insight", async ({ page, data, shot }) => {
  await data.shop();
  const team = data.team.id;
  await page.goto(at(team, DAILY));
  await run(page);
  await page.getByRole("combobox", { name: "Show as" }).click();
  await page.getByRole("option", { name: "Line chart" }).click();
  await expect(page.getByRole("combobox", { name: "Split by" })).toHaveText("browser");
  await shot("sql-chart");
  await page.getByRole("button", { name: "Save as insight" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Events by browser");
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("button", { name: "Close Events by browser" })).toBeVisible();

  await page.goto(`/project/${team}/insights`);
  await page.getByRole("link", { name: "Events by browser" }).click();
  await expect(page.getByRole("button", { name: "Firefox" }).or(page.getByText("Firefox")).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "PNG" })).toBeVisible();
  await shot("sql-insight");

  // Another browser has no tab of it.
  await page.evaluate(() => localStorage.clear());
  await page.getByRole("link", { name: "Open in the SQL editor" }).click();
  await expect(page.getByRole("textbox", { name: "SQL" })).toContainText("INTERVAL 30 DAY");
  await expect(page.getByRole("combobox", { name: "Show as" })).toHaveText("Line chart");
  await page.getByRole("combobox", { name: "Show as" }).click();
  await page.getByRole("option", { name: "Bar chart" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Insight saved")).toBeVisible();
  await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
});

test("a variable is defined, used and saved", async ({ page, data }) => {
  await data.shop(8);
  await page.goto(`/project/${data.team.id}/sql`);
  await page.getByRole("textbox", { name: "SQL" }).click();
  await page.keyboard.type("SELECT count() AS total FROM events WHERE event = ");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "New variable" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Which event");
  await page.getByLabel("Default value").fill("$pageview");
  await page.getByRole("button", { name: "Add variable" }).click();
  await expect(page.getByRole("textbox", { name: "SQL" })).toContainText("{variables.which_event}");
  await expect(page.getByLabel("Which event")).toHaveValue("$pageview");
  await run(page);
  await expect(page.getByRole("cell", { name: /^[1-9]\d*$/ })).toBeVisible();
  await page.getByLabel("Which event").fill("nothing");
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
  await page.getByRole("button", { name: "All time" }).click();
  await page.getByRole("button", { name: "Last 7 days" }).click();
  await run(page);
  await expect(page.getByRole("cell", { name: "1", exact: true })).toBeVisible();
});

test("events are found, filtered, sorted and shown", async ({ page, data, shot }) => {
  await data.shop(16);
  const team = data.team.id;
  await page.goto(`/project/${team}/activity/explore?date_from=all`);
  // The properties of persons are stored a moment after the events.
  await expect(async () => {
    await page.reload();
    await expect(page.getByRole("cell", { name: /^Shopper \d+$/ }).first()).toBeVisible({ timeout: 1000 });
  }).toPass();
  await shot("events");
  await page.getByRole("combobox", { name: "Event or action" }).click();
  await page.getByRole("option", { name: "order completed" }).click();
  await expect(page.getByRole("cell", { name: "$pageview" })).toHaveCount(0);
  await expect(page.getByText("All 13 rows")).toBeVisible();
  await page.getByRole("button", { name: "Person", exact: true }).click();
  await expect(page.getByRole("row").nth(1)).toContainText("Shopper 0");
  await page.getByRole("row").nth(1).getByRole("link").click();
  const panel = page.getByRole("dialog", { name: "order completed" });
  await expect(panel.getByRole("list", { name: "Properties of the event" })).toContainText("total");
  await shot("event");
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
  await expect(page.getByText("1 row", { exact: true })).toBeVisible();
  await expect(page.getByRole("cell", { name: "bought" })).toBeVisible();
});

test("a refused merge is explained", async ({ page, data, shot }) => {
  await data.capture([{ event: "$identify", distinct_id: "ann", properties: { $anon_distinct_id: "null" } }]);
  await page.goto(`/project/${data.team.id}/data-management/ingestion-warnings`);
  const warning = page.getByRole("article", { name: "Merge refused: this is no real ID" });
  await expect(async () => {
    await page.reload();
    await expect(warning).toBeVisible({ timeout: 1000 });
  }).toPass();
  await warning.getByText("Last example").click();
  await shot("ingestion-warnings");
  await warning.getByRole("link", { name: "Open event" }).click();
  await expect(page.getByRole("dialog", { name: "$identify" })).toBeVisible();
});
