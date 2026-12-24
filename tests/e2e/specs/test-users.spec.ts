// A project can say that new insights and lists leave out its own people. Then all of them start so.
import { sessionId } from "../fixtures.ts";
import { expect, test } from "../watched.ts";

/** In charts and tables of events, and in the products with lists of their own. */
const FILTER_OUT = "Filter out internal and test users";
const LEAVE_OUT = "Leave out internal and test users";
const HOUR = 3_600_000;

test("what is new leaves out internal and test users, once the project says so", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const project = `/project/${data.team.id}`;
  const own = [{ type: "event", key: "staff", operator: "is_not_set", value: "is_not_set" }];
  const saved = await page.request.patch(`/api/environments/${data.team.id}/`, { headers, data: { test_account_filters: own } });
  expect(saved.status()).toBe(200);
  const now = Date.now();
  const visit = (person: string, number: number, properties: object = {}) => ({
    event: "$pageview",
    distinct_id: person,
    timestamp: new Date(now - HOUR),
    properties: { $session_id: sessionId(now - HOUR, number), $current_url: "https://shop.example.test/", $host: "shop.example.test", $pathname: "/", ...properties },
  });
  // Two customers, and one of the team who looks three times.
  await data.capture([visit("bob", 1), visit("cid", 2), visit("ann", 3, { staff: "yes" }), visit("ann", 3, { staff: "yes" }), visit("ann", 3, { staff: "yes" })]);
  const ask = (person: string, properties: object = {}) => ({ event: "$ai_generation", distinct_id: person, timestamp: new Date(now - HOUR), properties: { $ai_trace_id: `by-${person}`, $ai_model: "small-model", ...properties } });
  await data.capture([ask("bob"), ask("ann", { staff: "yes" })]);

  await page.goto(`${project}/insights/new`);
  const leaveOut = page.getByRole("switch", { name: FILTER_OUT });
  /** The part of the editor that has the switch is closed at first. */
  const showFilters = () => page.getByRole("region", { name: "Filters", exact: true }).getByRole("button", { name: /^Filters/ }).click();
  await showFilters();
  await expect(leaveOut).not.toBeChecked();

  await page.goto(`${project}/settings/project`);
  await page.getByRole("switch", { name: "Enable this filter on all new insights" }).click();
  await expect(page.getByText("Project settings saved")).toBeVisible();
  await shot("test-users-setting");

  // A single number, so that the hour does not matter.
  const total = { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "$pageview" }], dateRange: { date_from: "-7d" }, trendsFilter: { display: "BoldNumber" } };
  await page.goto(`${project}/insights/new`);
  await showFilters();
  await expect(leaveOut).toBeChecked();
  await page.getByRole("combobox", { name: "Chart type" }).click();
  await page.getByRole("option", { name: "Number", exact: true }).click();
  const figure = page.getByRole("figure");
  await expect(figure.getByRole("button", { name: "2", exact: true })).toBeVisible();
  await leaveOut.click();
  await expect(figure.getByRole("button", { name: "5", exact: true })).toBeVisible();
  for (const type of ["FUNNELS", "RETENTION", "PATHS", "STICKINESS", "LIFECYCLE"]) {
    await page.goto(`${project}/insights/new?type=${type}`);
    await showFilters();
    await expect(leaveOut).toBeChecked();
  }

  // As in PostHog, web analytics starts with everybody.
  await page.goto(`${project}/web`);
  await expect(page.getByRole("region", { name: "Summary" }).getByRole("button", { name: /^Visitors 3/ })).toBeVisible();
  const inWeb = page.getByRole("switch", { name: "Filter test accounts" });
  await expect(inWeb).not.toBeChecked();
  await inWeb.click();
  await expect(page.getByRole("region", { name: "Summary" }).getByRole("button", { name: /^Visitors 2/ })).toBeVisible();

  await page.goto(`${project}/ai?view=generations`);
  const inAi = page.getByRole("switch", { name: LEAVE_OUT });
  await expect(inAi).toBeChecked();
  const calls = page.getByRole("cell", { name: "small-model" });
  await expect(calls).toHaveCount(1);
  await inAi.click();
  await expect(calls).toHaveCount(2);

  await page.goto(`${project}/activity/explore?date_from=-24h`);
  await expect(leaveOut).toBeChecked();
  const events = page.getByRole("table", { name: "Events" });
  await expect(events.getByRole("cell", { name: "Pageview" })).toHaveCount(2);
  await leaveOut.click();
  await expect(events.getByRole("cell", { name: "Pageview" })).toHaveCount(5);

  await page.goto(`${project}/replay`);
  await page.getByRole("button", { name: /^Filters/ }).click();
  await expect(page.getByRole("switch", { name: LEAVE_OUT })).toBeChecked();

  // What is stored says itself what it counts.
  const made = await page.request.post(`/api/projects/${data.team.id}/insights/`, { headers, data: { name: "All visits", saved: true, query: { kind: "InsightVizNode", source: total } } });
  await page.goto(`${project}/insights/${(await made.json()).short_id}/edit`);
  await showFilters();
  await expect(leaveOut).not.toBeChecked();
  await expect(figure.getByRole("button", { name: "5", exact: true })).toBeVisible();
});
