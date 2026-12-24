// From the page of a feature to what an SDK or a visitor gets, on the real server.
import type { APIRequestContext } from "@playwright/test";
import { type Data, expect, test } from "../fixtures.ts";

/** Changes show within seconds, but not at once. */
const SOON = { timeout: 15_000 };

async function flagFor(request: APIRequestContext, data: Data, key: string, user: string): Promise<boolean | undefined> {
  const answer = await request.post("/flags/?v=2", { data: { token: data.team.token, distinct_id: user } });
  expect(answer.status()).toBe(200);
  return (await answer.json()).flags[key]?.enabled;
}

/** Like the button in the page, but for calls that no page makes. */
async function make(data: Data, what: string, body: unknown): Promise<{ id: number; short_id: string }> {
  const answer = await fetch(`${data.api.url}/api/projects/${data.team.id}/${what}/`, {
    method: "POST",
    headers: { authorization: `Bearer ${data.accounts.apiKey}`, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!answer.ok) throw new Error(`${what} answered ${answer.status}: ${await answer.text()}`);
  return answer.json();
}

test("a flag that is made and turned off reaches the SDKs", async ({ page, data }) => {
  const list = `/project/${data.team.id}/feature_flags`;
  await page.goto(`${list}/new`);
  await page.getByLabel("Flag key", { exact: true }).fill("new-checkout");
  await page.getByLabel("Rollout percentage", { exact: true }).fill("100");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page).toHaveURL(/feature_flags\/\d+$/);
  await expect.poll(() => flagFor(page.request, data, "new-checkout", "ann"), SOON).toBe(true);

  await page.goto(list);
  await page.getByRole("switch", { name: /^Enabled ?: new-checkout$/ }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Disable only" }).click();
  await expect(page.getByRole("switch", { name: /^Disabled ?: new-checkout$/ })).toBeVisible();
  // Flags that are off are left out, or false.
  await expect.poll(async () => (await flagFor(page.request, data, "new-checkout", "ann")) ?? false, SOON).toBe(false);
});

test("a cohort from a list decides about a flag", async ({ page, data }) => {
  await data.shop(8);
  await page.goto(`/project/${data.team.id}/cohorts/new?type=static`);
  await page.getByRole("textbox", { name: "Name", exact: true }).fill("Testers");
  const csv = Buffer.from("shopper-1\nshopper-2\nnobody\n");
  await page.getByLabel("CSV file").setInputFiles({ name: "testers.csv", mimeType: "text/csv", buffer: csv });
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Testers" })).toBeVisible();
  await expect(page.getByText(/1 of the 3 IDs/)).toBeVisible();
  const id = Number(new URL(page.url()).pathname.split("/").at(-1));
  await make(data, "feature_flags", {
    key: "for-testers",
    active: true,
    filters: { groups: [{ properties: [{ type: "cohort", key: "id", value: id, operator: "in" }], rollout_percentage: 100 }] },
  });
  await expect.poll(() => flagFor(page.request, data, "for-testers", "shopper-1"), SOON).toBe(true);
  expect(await flagFor(page.request, data, "for-testers", "shopper-3")).toBe(false);
});

test("a dashboard is shared with people without an account", async ({ page, data, browser, baseURL, shot }) => {
  await data.shop();
  const source = { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "order completed" }], dateRange: { date_from: "-30d" } };
  const insight = await make(data, "insights", { name: "Orders", saved: true, query: { kind: "InsightVizNode", source } });
  const dashboard = await make(data, "dashboards", { name: "Shop overview" });
  await make(data, `dashboards/${dashboard.id}/add_insight`, { insight_id: insight.id });
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  await expect(page.getByRole("figure", { name: "Orders" })).toBeVisible();
  await page.getByRole("button", { name: "Share", exact: true }).click();
  await page.getByRole("switch", { name: "Share with a link" }).click();
  const link = await page.getByText(/\/shared\/\w+/).first().textContent();
  const path = link?.match(/\/shared\/[\w-]+/)?.[0] ?? "";

  const visitor = await browser.newContext({ baseURL });
  const shared = await visitor.newPage();
  await shared.goto(path);
  await expect(shared.getByRole("heading", { level: 1, name: "Shop overview" })).toBeVisible();
  await expect(shared.getByRole("figure", { name: "Orders" })).toBeVisible();
  await shot("shared-dashboard", { page: shared });
  // The link opens this and nothing else.
  expect((await shared.request.get(`/api/projects/${data.team.id}/dashboards/`)).status()).toBe(401);

  await page.getByRole("switch", { name: "Share with a link" }).click();
  await expect(async () => {
    await shared.reload();
    await expect(shared.getByRole("heading", { name: "This link does not work" })).toBeVisible({ timeout: 2000 });
  }).toPass(SOON);
  await visitor.close();
});

test("a recording plays @slow", async ({ page, data, shot }) => {
  // Uploads wait up to 30 s for others, to share a file.
  test.setTimeout(100_000);
  const now = Date.now();
  const session = "0197c5a0-0001-7000-8000-000000000001";
  const element = (id: number, tagName: string, childNodes: unknown[]) => ({ type: 2, tagName, attributes: {}, childNodes, id });
  const text = (id: number, textContent: string) => ({ type: 3, textContent, id });
  const document = {
    type: 0, id: 1,
    childNodes: [element(2, "html", [element(3, "head", []), element(4, "body", [element(5, "h1", [text(6, "Beans of the month")])])])],
  };
  const items = [
    { type: 4, timestamp: now - 5000, data: { href: "https://shop.example.test/", width: 1280, height: 720 } },
    { type: 2, timestamp: now - 4900, data: { node: document, initialOffset: { left: 0, top: 0 } } },
    { type: 3, timestamp: now - 1000, data: { source: 0, texts: [{ id: 6, value: "Sold out" }], attributes: [], removes: [], adds: [] } },
  ];
  const properties = { token: data.team.token, distinct_id: "ann", $session_id: session, $window_id: session, $lib: "web", $snapshot_data: items };
  const upload = await page.request.post("/s/", { data: [{ event: "$snapshot", properties }] });
  expect(upload.status()).toBe(200);
  await expect(async () => expect((await data.api.recording(data.team, session)).length).toBe(3)).toPass({ timeout: 60_000 });

  await page.goto(`/project/${data.team.id}/replay/${session}`);
  const recorded = page.frameLocator('iframe[title="Recorded page"]');
  await expect(recorded.getByText("Beans of the month")).toBeVisible();
  await page.getByRole("button", { name: /^Play( again)? \(space\)$/ }).click();
  await expect(recorded.getByText("Sold out")).toBeVisible({ timeout: 15_000 });
  await shot("replay");
  // Short visits are hidden if nobody says how long they have to be.
  await page.goto(`/project/${data.team.id}/replay?min=0`);
  await expect(page.getByRole("region", { name: "Recordings: rows" }).getByRole("button", { name: /^ann/ })).toBeVisible();
  await shot("replay-list");
});

test("an error becomes an issue that can be resolved", async ({ page, data, shot }) => {
  const frame = { filename: "https://shop.example.test/app.js", function: "addToCart", lineno: 42, colno: 7, in_app: true, platform: "web:javascript" };
  const exception = { type: "TypeError", value: "item is undefined", mechanism: { handled: false, type: "generic" }, stacktrace: { type: "raw", frames: [frame] } };
  await data.capture(["ann", "bob"].map((distinct_id) => ({
    event: "$exception", distinct_id, properties: { $exception_list: [exception], $exception_level: "error" },
  })));
  const list = `/project/${data.team.id}/error_tracking`;
  await expect(async () => {
    await page.goto(list);
    await expect(page.getByRole("link", { name: "TypeError" })).toHaveCount(1, { timeout: 3000 });
  }).toPass({ timeout: 20_000 });
  await page.getByRole("link", { name: "TypeError" }).click();
  await expect(page.getByText("addToCart").first()).toBeVisible();
  await shot("error-issue");
  await page.getByRole("button", { name: "Resolve" }).click();
  await expect(page.getByRole("button", { name: "Status: Resolved" })).toBeVisible();
  await page.goto(list);
  await expect(page.getByRole("heading", { level: 1 }).first()).toBeVisible();
  await expect(page.getByRole("link", { name: "TypeError" })).toHaveCount(0);
});

test("a survey is made, launched and asked for by the SDK", async ({ page, data, shot }) => {
  const surveys = async (): Promise<string[]> => {
    const answer = await page.request.get(`/api/surveys/?token=${data.team.token}`);
    expect(answer.status()).toBe(200);
    const all = (await answer.json()).surveys as { name: string; start_date: string | null; end_date: string | null }[];
    return all.filter((one) => one.start_date && !one.end_date).map((one) => one.name);
  };
  await page.goto(`/project/${data.team.id}/surveys/new`);
  await page.getByRole("button", { name: /^More templates/ }).click();
  await page.getByRole("button", { name: /Customer satisfaction/ }).click();
  await page.getByLabel("Name", { exact: true }).fill("Checkout feedback");
  await page.getByRole("button", { name: "Save as draft" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Checkout feedback" })).toBeVisible();
  expect(await surveys()).toEqual([]);
  await page.getByRole("button", { name: "Launch survey" }).click();
  await page.getByRole("dialog", { name: "Launch this survey?" }).getByRole("button", { name: "Launch", exact: true }).click();
  await expect(page.getByText("Running", { exact: true })).toBeVisible();
  await expect.poll(surveys, SOON).toEqual(["Checkout feedback"]);
  await shot("survey");
});

test("logs and traces sent with OpenTelemetry are found", async ({ page, data, shot }) => {
  const trace = "5b8efff798038103d269b633813fc60c";
  const nanos = (secondsAgo: number) => `${Date.now() - secondsAgo * 1000}000000`;
  const resource = { attributes: [{ key: "service.name", value: { stringValue: "checkout" } }] };
  const record = (severityText: string, stringValue: string) => ({
    timeUnixNano: nanos(20), severityText, body: { stringValue }, traceId: trace, spanId: "eee19b7ec3c1b174",
  });
  const span = (spanId: string, name: string, from: number, to: number, parentSpanId = "") => ({
    traceId: trace, spanId, parentSpanId, name, kind: 2, startTimeUnixNano: nanos(from), endTimeUnixNano: nanos(to),
  });
  const logRecords = [record("ERROR", "payment refused"), record("INFO", "basket opened")];
  const spans = [span("eee19b7ec3c1b174", "POST /orders", 22, 20), span("eee19b7ec3c1b175", "charge card", 21, 20, "eee19b7ec3c1b174")];
  for (const [path, body] of [
    ["logs", { resourceLogs: [{ resource, scopeLogs: [{ logRecords }] }] }],
    ["traces", { resourceSpans: [{ resource, scopeSpans: [{ spans }] }] }],
  ] as const) {
    const answer = await page.request.post(`/i/v1/${path}`, { headers: { authorization: `Bearer ${data.team.token}` }, data: body });
    expect(answer.status()).toBe(200);
  }

  await expect(async () => {
    await page.goto(`/project/${data.team.id}/logs`);
    await expect(page.getByText("basket opened")).toBeVisible({ timeout: 3000 });
  }).toPass({ timeout: 30_000 });
  await page.getByRole("searchbox", { name: "Search logs" }).fill("refused");
  await expect(page.getByText("basket opened")).toHaveCount(0);
  await shot("logs");
  await page.getByRole("table", { name: "Logs" }).getByText("payment refused").first().click();
  await page.getByRole("dialog", { name: "Log details" }).getByRole("button", { name: "View trace" }).click();
  await expect(page.getByRole("list", { name: "Spans" }).getByText("charge card")).toBeVisible();
  await page.goto(`/project/${data.team.id}/traces/${trace}`);
  await expect(page.getByRole("heading", { level: 1, name: "POST /orders" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Spans" }).getByText("charge card")).toBeVisible();
  await shot("trace");
  await page.goto(`/project/${data.team.id}/traces`);
  await expect(page.getByText("POST /orders").first()).toBeVisible();
});

test("a call to a model is shown with its messages", async ({ page, data, shot }) => {
  await data.capture([{
    event: "$ai_generation", distinct_id: "ann",
    properties: {
      $ai_trace_id: "order-help-1", $ai_model: "claude-haiku-5-5", $ai_provider: "anthropic", $ai_latency: 1.2,
      $ai_input: [{ role: "user", content: "Where is my coffee?" }],
      $ai_output_choices: [{ role: "assistant", content: "It arrives tomorrow." }],
      $ai_input_tokens: 12, $ai_output_tokens: 6,
    },
  }]);
  await page.goto(`/project/${data.team.id}/ai/traces/order-help-1`);
  await expect(page.getByText("Where is my coffee?").first()).toBeVisible();
  await expect(page.getByText("It arrives tomorrow.").first()).toBeVisible();
  await shot("ai-trace");
  await page.goto(`/project/${data.team.id}/ai?view=traces`);
  await expect(page.getByRole("link", { name: /order-help-1/ }).first()).toBeVisible();
});

test("planned changes of a flag happen, repeat and can be removed @slow", async ({ page, data, shot }) => {
  // What is due is looked for twice a minute.
  test.setTimeout(150_000);
  const { id } = await make(data, "feature_flags", { key: "winter-sale", active: false, filters: { groups: [{ properties: [], rollout_percentage: 100 }] } });
  await page.goto(`/project/${data.team.id}/feature_flags/${id}?tab=schedule`);
  /** The form is open as long as nothing is planned. */
  const form = page.getByRole("region", { name: "Schedule a change" });
  const plan = async (state: "enabled" | "disabled", repeat?: string) => {
    await expect(form.or(page.getByRole("button", { name: "Schedule a change" })).first()).toBeVisible();
    if (!(await form.isVisible())) await page.getByRole("button", { name: "Schedule a change" }).click();
    const status = form.getByRole("switch", { name: /Flag will be/ });
    if (!((await status.getAttribute("aria-checked")) === String(state === "enabled"))) await status.click();
    if (repeat) {
      await form.getByLabel("Repeats").click();
      await page.getByRole("option", { name: repeat, exact: true }).click();
    }
    // A time in the browser's clock is not needed: the job looks at the database, which the test changes.
    await form.getByLabel("Date and time").fill("2030-01-04T09:00");
    await form.getByRole("button", { name: "Schedule", exact: true }).click();
    await expect(page.getByText("Change scheduled successfully").first()).toBeVisible();
  };
  const due = (repeats: boolean) =>
    data.sql(`UPDATE scheduled_flag_changes SET run_at = now() - interval '1 minute' WHERE flag_id = ${id} AND executed_at IS NULL AND is_recurring = ${repeats};`);
  const isOn = async () => (await flagFor(page.request, data, "winter-sale", "ann")) ?? false;

  await plan("enabled");
  await expect(page.getByText("Scheduled", { exact: true })).toBeVisible();
  expect(await isOn()).toBe(false);
  await due(false);
  await expect.poll(isOn, { timeout: 50_000 }).toBe(true);
  await page.reload();
  await page.getByRole("button", { name: "History (1)" }).click();
  await expect(page.getByText("Complete", { exact: true })).toBeVisible();

  await plan("disabled", "Daily");
  const repeating = page.getByRole("listitem").filter({ hasText: "Every day at" });
  await expect(repeating.getByText("Recurring")).toBeVisible();
  await due(true);
  await expect.poll(isOn, { timeout: 50_000 }).toBe(false);
  await page.reload();
  await expect(repeating.getByText("Recurring")).toBeVisible();
  await expect(repeating.getByText(/Last run/)).toBeVisible();
  const next = await data.sql(`SELECT run_at > now() FROM scheduled_flag_changes WHERE flag_id = ${id} AND is_recurring;`);
  expect(next.trim()).toBe("t");
  await shot("planned-changes");

  await repeating.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete" }).click();
  await expect(repeating).toBeHidden();
  await expect(page.getByRole("button", { name: "History (1)" })).toBeVisible();
});
