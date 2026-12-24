// Every page of the menu with the data of a small shop, and once more in a project without any,
// and one of everything that people can make: pictures in both themes and on a phone, no errors,
// and nothing wider than the screen.
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { type Data, expect, patient, test as base } from "../fixtures.ts";

const VIEWS = [
  { name: "light", width: 1440, height: 900, colorScheme: "light" },
  { name: "dark", width: 1440, height: 900, colorScheme: "dark" },
  { name: "phone", width: 390, height: 844, colorScheme: "light" },
] as const;

/** Opens the page in all views, one after the other, and takes pictures. What is wrong is told at the end of the test, all at once. */
const test = base.extend<{ look: (name: string, path: string) => Promise<void> }>({
  look: async ({ page: own, context, shot }, use) => {
    let where = "";
    const listen = (page: Page) => {
      const problems: string[] = [];
      page.on("pageerror", (error) => problems.push(`${where}: ${error}`));
      page.on("console", (message) => message.type() === "error" && problems.push(`${where}: ${message.text()}`));
      page.on("response", (answer) => {
        if (answer.status() >= 400) problems.push(`${where}: ${answer.status()} ${answer.request().method()} ${new URL(answer.url()).pathname}`);
      });
      return problems;
    };
    const ofTest = listen(own);
    const tabs: { page: Page; view: (typeof VIEWS)[number]; problems: string[] }[] = [];
    for (const { colorScheme, ...view } of VIEWS) {
      const page = patient(await context.newPage());
      await page.setViewportSize({ width: view.width, height: view.height });
      await page.emulateMedia({ colorScheme });
      tabs.push({ page, view: { colorScheme, ...view } as (typeof VIEWS)[number], problems: listen(page) });
    }
    await use(async (name, path) => {
      where = name;
      for (const { page, view: { name: view }, problems } of tabs) {
        const open = async () => {
          await page.goto(path);
          await expect(page.getByRole("heading", { level: 1 }).first(), name).toBeVisible();
          // Live pages never fall silent.
          await page.waitForLoadState("networkidle", { timeout: 3000 }).catch(() => undefined);
          const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
          if (wide > 0) problems.push(`${name}: ${wide} px too wide (${view})`);
          if ((await page.getByText(/went wrong|not found/i).count()) > 0) problems.push(`${name}: shows an error (${view})`);
          await shot(`page-${name}-${view}`, { page, sizes: false });
        };
        const before = problems.length;
        await open();
        // Containers that start on this computer change its network, and Chromium then drops what is
        // under way. That is not the fault of the page: look again. What stays is told.
        for (let again = 0; again < 3 && problems.slice(before).some((problem) => problem.includes("ERR_NETWORK_CHANGED")); again++) {
          problems.length = before;
          await open();
        }
      }
    });
    expect([ofTest, ...tabs.map(({ problems }) => problems)].flat()).toEqual([]);
  },
});

async function menu(page: Page) {
  const links = page.getByRole("navigation", { name: "Main" }).getByRole("link");
  await expect(links.first()).toBeVisible();
  // What somebody has starred can stand there a second time.
  return [...new Set(await links.evaluateAll((all) => all.map((one) => new URL((one as HTMLAnchorElement).href).pathname)))];
}

for (const filled of [true, false]) {
  test(`all pages ${filled ? "with data" : "of an empty project"}`, async ({ page, data, look }) => {
    test.setTimeout(240_000);
    if (filled) await data.shop();
    await page.goto(`/project/${data.team.id}/settings`);
    const paths = await menu(page);
    expect(paths.length).toBeGreaterThan(8);
    for (const path of paths) {
      const name = path.replace(/^\/project\/\d+\//, "").replaceAll("/", "_");
      await look(filled ? name : `empty-${name}`, path);
    }
  });
}

type Made = { id: number; short_id: string };

/** Sends something with the API key of the test user. */
async function ask<Answer = { results: unknown }>(data: Data, what: string, body: unknown): Promise<Answer> {
  const answer = await fetch(`${data.api.url}/api/projects/${data.team.id}/${what}/`, {
    method: "POST",
    headers: { authorization: `Bearer ${data.accounts.apiKey}`, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!answer.ok) throw new Error(`${what} answered ${answer.status}: ${await answer.text()}`);
  return (await answer.json()) as Answer;
}

const make = (data: Data, what: string, body: unknown) => ask<Made>(data, what, body);

test("one of everything", async ({ page, data, look }) => {
  test.setTimeout(240_000);
  await data.shop();
  const project = `/project/${data.team.id}`;
  const file = new URL("../../../fixtures/insights/editor-queries.json", import.meta.url);
  // The shop has other names for its orders.
  const queries = JSON.parse(readFileSync(file, "utf8").replaceAll("order placed", "order completed")) as Record<string, unknown>;
  const made: [string, Made][] = [];
  for (const [name, source] of Object.entries(queries)) {
    made.push([name, await make(data, "insights", { name: `Shop ${name}`, saved: true, query: { kind: "InsightVizNode", source } })]);
  }
  const dashboard = await make(data, "dashboards", { name: "Shop overview", description: "What we look at every morning." });
  await make(data, `dashboards/${dashboard.id}/create_text_tile`, { body: "**Shop** numbers of the last week" });
  for (const [, { id }] of made) await make(data, `dashboards/${dashboard.id}/add_insight`, { insight_id: id });
  const pro = { type: "person", key: "plan", value: ["pro"], operator: "exact" };
  // Persons come to ClickHouse a moment after their events, and a cohort has who is there when it is calculated.
  await expect(async () => {
    const found = await ask(data, "query", { refresh: "force_blocking", query: { kind: "HogQLQuery", query: "SELECT count() FROM persons WHERE properties.plan = 'pro'" } });
    expect(found.results).toEqual([[10]]);
  }).toPass({ timeout: 30_000 });
  const cohort = await make(data, "cohorts", {
    name: "Paying customers",
    filters: { properties: { type: "OR", values: [{ type: "AND", values: [pro] }] } },
  });
  const flag = await make(data, "feature_flags", {
    key: "new-checkout",
    name: "Checkout on one page",
    active: true,
    filters: { groups: [{ properties: [pro], rollout_percentage: 50 }] },
  });
  const action = await make(data, "actions", { name: "Bought something", steps: [{ event: "order completed" }] });
  await make(data, "annotations", { content: "New prices", date_marker: new Date(Date.now() - 3 * 86_400_000).toISOString(), scope: "project" });

  await look("dashboard-filled", `${project}/dashboard/${dashboard.id}`);
  for (const [name, { short_id }] of made) await look(`insight-${name}`, `${project}/insights/${short_id}`);
  await look("insight-new", `${project}/insights/new`);
  await look("flag", `${project}/feature_flags/${flag.id}`);
  await look("flag-edit", `${project}/feature_flags/${flag.id}/edit`);
  await page.goto(`${project}/cohorts/${cohort.id}`);
  await expect(page.getByRole("heading", { name: "Persons in this cohort (10)" })).toBeVisible({ timeout: 30_000 });
  await look("cohort", `${project}/cohorts/${cohort.id}`);
  await look("action", `${project}/actions/${action.id}`);
  for (const list of ["insights", "dashboard", "cohorts", "actions", "feature_flags", "annotations", "home"]) {
    await look(`list-${list}`, `${project}/${list}`);
  }
});

test("an experiment with results, and destinations", async ({ data, look }) => {
  test.setTimeout(240_000);
  await data.shop();
  const project = `/project/${data.team.id}`;
  const day = 86_400_000;
  const start = Date.now() - 20 * day;
  const experiment = await make(data, "experiments", {
    name: "Short form",
    description: "Fewer questions, more orders?",
    feature_flag_key: "short-form",
    start_date: new Date(start).toISOString(),
    metrics: [{ kind: "ExperimentMetric", metric_type: "mean", goal: "increase", source: { kind: "EventsNode", event: "order completed" } }],
  });
  await data.capture(
    Array.from({ length: 40 }, (_, user) => ({
      event: "$feature_flag_called",
      distinct_id: `shopper-${user}`,
      timestamp: new Date(start + day),
      properties: { $feature_flag: "short-form", $feature_flag_response: user % 8 < 4 ? "control" : "test" },
    })),
  );
  // Made after the events, so that it sends nothing.
  const destination = await make(data, "destinations", { name: "Orders to the shop", template_id: "webhook", inputs: { url: "https://shop.example.test/orders" }, filters: { events: [{ id: "order completed", name: "order completed", type: "events" }] } });

  await look("experiment", `${project}/experiments/${experiment.id}`);
  await look("experiment-new", `${project}/experiments/new`);
  await look("destination", `${project}/destinations/${destination.id}`);
  await look("destination-new", `${project}/destinations/new`);
  await look("destination-webhook", `${project}/destinations/new?template=webhook`);
  await look("export-new", `${project}/batch_exports/new`);
  for (const list of ["experiments", "destinations"]) await look(`list-${list}`, `${project}/${list}`);
});

test("a survey with answers, logs, traces, an error and an AI call", async ({ page, data, look }) => {
  test.setTimeout(240_000);
  const project = `/project/${data.team.id}`;
  const minutes = (ago: number) => new Date(Date.now() - ago * 60_000);
  const survey = await make(data, "surveys", {
    name: "After the order",
    type: "popover",
    start_date: minutes(3000).toISOString(),
    questions: [
      { id: "q1", type: "rating", question: "How likely are you to recommend us?", scale: 10, display: "number", isNpsQuestion: true },
      { id: "q2", type: "open", question: "What can we do better?" },
    ],
  });
  const people = Array.from({ length: 12 }, (_, user) => ({ distinct_id: `shopper-${user}`, timestamp: minutes(100 - user) }));
  await data.capture([
    ...people.map((one) => ({ ...one, event: "survey shown", properties: { $survey_id: survey.id } })),
    ...people.slice(0, 8).map((one, user) => ({
      ...one,
      event: "survey sent",
      properties: { $survey_id: survey.id, $survey_response_q1: String(3 + user), $survey_response_q2: user % 2 ? "Faster delivery" : "More colours", $survey_completed: true },
    })),
    ...people.slice(0, 5).map((one) => ({
      ...one,
      event: "$exception",
      properties: {
        $exception_list: [
          {
            type: "TypeError",
            value: "Cannot read properties of undefined (reading 'price')",
            mechanism: { handled: false, type: "onerror" },
            stacktrace: { type: "raw", frames: [{ platform: "web:javascript", filename: "https://shop.example.test/cart.js", function: "total", lineno: 12, colno: 8, in_app: true }] },
          },
        ],
        $current_url: "https://shop.example.test/cart",
      },
    })),
    ...people.slice(0, 3).map((one, call) => ({
      ...one,
      event: "$ai_generation",
      properties: {
        $ai_trace_id: `trace-${call}`,
        $ai_model: "gpt-4o",
        $ai_provider: "openai",
        $ai_input: [{ role: "user", content: "Which shoes fit a wide foot?" }],
        $ai_output_choices: [{ role: "assistant", content: "Look for the letter E in the size." }],
        $ai_input_tokens: 120,
        $ai_output_tokens: 40,
        $ai_latency: 1.2,
      },
    })),
  ]);

  const nanos = (time: Date, more = 0) => String((time.getTime() + more) * 1_000_000);
  const text = (key: string, stringValue: string) => ({ key, value: { stringValue } });
  const resource = { attributes: [text("service.name", "shop-api")] };
  const send = async (path: string, body: unknown) => {
    const headers = { authorization: `Bearer ${data.team.token}`, "content-type": "application/json" };
    const answer = await fetch(`${data.api.url}${path}`, { method: "POST", headers, body: JSON.stringify(body) });
    expect(answer.status, path).toBe(200);
  };
  const traceId = "0af7651916cd43dd8448eb211c80319c";
  await send("/i/v1/logs", {
    resourceLogs: [
      {
        resource,
        scopeLogs: [
          {
            logRecords: Array.from({ length: 30 }, (_, line) => ({
              timeUnixNano: nanos(minutes(line)),
              severityText: ["info", "info", "warn", "error"][line % 4],
              body: { stringValue: ["Order received", "Mail sent", "Payment is slow", "Payment failed"][line % 4] },
              attributes: [text("order", `A-${line}`)],
              ...(line === 3 && { traceId, spanId: "b7ad6b7169203331" }),
            })),
          },
        ],
      },
    ],
  });
  const at = minutes(3);
  const span = (spanId: string, parentSpanId: string, name: string, from: number, to: number, code: number) => ({
    traceId, spanId, parentSpanId, name, kind: 2, startTimeUnixNano: nanos(at, from), endTimeUnixNano: nanos(at, to), status: { code },
  });
  await send("/i/v1/traces", {
    resourceSpans: [
      {
        resource,
        scopeSpans: [
          {
            spans: [
              span("b7ad6b7169203331", "", "POST /orders", 0, 420, 2),
              span("b7ad6b7169203332", "b7ad6b7169203331", "SELECT stock", 20, 90, 1),
              span("b7ad6b7169203333", "b7ad6b7169203331", "Pay by card", 100, 400, 2),
            ],
          },
        ],
      },
    ],
  });
  for (const [path, seen] of [["logs", "Payment failed"], ["traces", "POST /orders"]] as const) {
    await expect(async () => {
      await page.goto(`${project}/${path}`);
      await expect(page.getByText(seen).first()).toBeVisible({ timeout: 3000 });
    }).toPass({ timeout: 40_000 });
  }

  await look("survey", `${project}/surveys/${survey.id}`);
  await look("survey-edit", `${project}/surveys/${survey.id}/edit`);
  await look("survey-new", `${project}/surveys/new`);
  await look("logs-filled", `${project}/logs`);
  await look("logs-settings", `${project}/logs/settings`);
  await look("traces-filled", `${project}/traces`);
  await look("trace", `${project}/traces/${traceId}`);
  await look("ai-filled", `${project}/ai`);
  await look("ai-trace", `${project}/ai/traces/trace-0`);
  await look("issues-filled", `${project}/error_tracking`);
  // The pictures have tabs of their own.
  await page.goto(`${project}/error_tracking`);
  await page.getByRole("link", { name: /TypeError/ }).first().click();
  await expect(page).toHaveURL(/error_tracking\/[0-9a-f-]{36}/);
  await look("issue", new URL(page.url()).pathname);
  await look("list-surveys", `${project}/surveys`);
});
