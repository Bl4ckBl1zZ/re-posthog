// A project with one of everything that the app can show, on the real server. All of it is made up.
import { expect } from "@playwright/test";
import { type Data, sessionId } from "./fixtures.ts";

type Made = Record<string, any>;

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

/** Sends something with the API key of the test user. */
export async function ask(data: Data, method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE", path: string, body?: unknown): Promise<Made> {
  const answer = await fetch(`${data.api.url}/api/projects/${data.team.id}/${path}`, {
    method,
    headers: { authorization: `Bearer ${data.accounts.apiKey}`, "content-type": "application/json" },
    ...(body !== undefined && { body: JSON.stringify(body) }),
  });
  const text = await answer.text();
  if (!answer.ok) throw new Error(`${method} ${path} answered ${answer.status}: ${text.slice(0, 500)}`);
  return text === "" ? {} : (JSON.parse(text) as Made);
}

const list = (answer: Made): Made[] => (Array.isArray(answer) ? answer : answer.results) as Made[];

async function send(data: Data, path: string, body: unknown, headers = {}) {
  const answer = await fetch(`${data.api.url}${path}`, {
    method: "POST",
    headers: { authorization: `Bearer ${data.team.token}`, "content-type": "application/json", ...headers },
    body: JSON.stringify(body),
  });
  if (!answer.ok) throw new Error(`${path} answered ${answer.status}: ${await answer.text()}`);
}

const rating = { id: "q1", type: "rating", question: "How likely are you to recommend us?", scale: 10, display: "number", isNpsQuestion: true };
const errorOf = (type: string, value: string) => ({
  $exception_list: [
    {
      type,
      value,
      mechanism: { handled: false, type: "onerror" },
      stacktrace: { type: "raw", frames: [{ platform: "web:javascript", filename: "https://shop.example.test/cart.js", function: "total", lineno: 12, colno: 8, in_app: true }] },
    },
  ],
  $exception_level: "error",
  $current_url: "https://shop.example.test/cart",
});

export const TRACE = "0af7651916cd43dd8448eb211c80319c";
const nanos = (time: number) => String(Math.round(time) * 1_000_000);

/** The ids that stand in addresses. */
export interface Filled {
  session: string;
  person: string;
  issue: string;
  dashboard: number;
  shared: string;
  insight: string;
  insights: Record<string, string>;
  flag: number;
  cohort: number;
  action: number;
  experiment: number;
  draft: number;
  metric: number;
  survey: string;
  feature: string;
  destination: string;
  batchExport: string;
  alert: string;
  logAlert: string;
  subscription: number;
  variable: string;
  playlist: string;
  rule: string;
  event: string;
  property: string;
}

export async function fill(data: Data): Promise<Filled> {
  const post = (path: string, body: unknown) => ask(data, "POST", path, body);
  const settings = { capture_console_log_opt_in: true, capture_performance_opt_in: true, autocapture_exceptions_opt_in: true };
  const changed = await fetch(`${data.api.url}/api/environments/${data.team.id}/`, {
    method: "PATCH",
    headers: { authorization: `Bearer ${data.accounts.apiKey}`, "content-type": "application/json" },
    body: JSON.stringify({ session_recording_opt_in: true, settings, surveys_opt_in: true }),
  });
  if (!changed.ok) throw new Error(`the settings answered ${changed.status}: ${await changed.text()}`);

  await data.shop();
  const now = Date.now();
  const start = now - 40 * MINUTE;
  const session = sessionId(start, 77);
  const survey = await post("surveys/", { name: "After the order", type: "popover", start_date: new Date(now - 2 * DAY).toISOString(), questions: [rating, { id: "q2", type: "open", question: "What can we do better?" }] });
  const experimentStart = now - 13 * DAY;
  const experiment = await post("experiments/", {
    name: "Short form",
    description: "Fewer questions, more orders?",
    feature_flag_key: "short-form",
    start_date: new Date(experimentStart).toISOString(),
    metrics: [{ kind: "ExperimentMetric", metric_type: "mean", goal: "increase", source: { kind: "EventsNode", event: "order completed" } }],
  });
  const people = Array.from({ length: 12 }, (_, user) => ({ distinct_id: `shopper-${user}`, timestamp: new Date(now - (30 - user) * MINUTE) }));
  const company = (key: string, name: string, employees: number) => ({ event: "$groupidentify", distinct_id: "shopper-1", properties: { $group_type: "company", $group_key: key, $group_set: { name, employees } } });
  await data.capture([
    company("acme", "Acme", 40),
    company("globex", "Globex", 900),
    ...people.map((one, user) => ({ ...one, event: "order completed", properties: { total: 20 + user, $groups: { company: user % 2 ? "acme" : "globex" } } })),
    ...people.map((one) => ({ ...one, event: "survey shown", properties: { $survey_id: survey.id } })),
    ...people.slice(0, 8).map((one, user) => ({
      ...one,
      event: "survey sent",
      properties: { $survey_id: survey.id, $survey_response_q1: String(3 + user), $survey_response_q2: user % 2 ? "Faster delivery" : "More colours", $survey_completed: true },
    })),
    ...people.slice(0, 5).map((one) => ({ ...one, event: "$exception", properties: { ...errorOf("TypeError", "Cannot read properties of undefined (reading 'price')"), $session_id: session, $trace_id: TRACE, $span_id: "b7ad6b7169203331" } })),
    ...people.slice(0, 2).map((one) => ({ ...one, event: "$exception", properties: errorOf("RangeError", "Invalid array length") })),
    ...people.slice(0, 4).map((one, call) => ({
      ...one,
      event: "$ai_generation",
      properties: {
        $ai_trace_id: `trace-${call}`,
        $ai_session_id: "chat-1",
        $ai_model: "gpt-4o",
        $ai_provider: "openai",
        $ai_input: [{ role: "user", content: "Which shoes fit a wide foot?" }],
        $ai_output_choices: [{ role: "assistant", content: "Look for the letter E in the size." }],
        $ai_input_tokens: 120,
        $ai_output_tokens: 40,
        $ai_latency: 1.2,
        $ai_is_error: call === 3,
        ...(call === 3 && { $ai_error: "Rate limit reached" }),
      },
    })),
    ...people.map((one, user) => ({ ...one, event: "$web_vitals", properties: { $session_id: sessionId(one.timestamp, 200 + user), $pathname: "/", $current_url: "https://shop.example.test/", $web_vitals_LCP_value: 1800 + user * 90, $web_vitals_INP_value: 90 + user, $web_vitals_FCP_value: 900 + user * 10, $web_vitals_CLS_value: 0.02 } })),
    ...Array.from({ length: 40 }, (_, user) => ({
      event: "$feature_flag_called",
      distinct_id: `shopper-${user}`,
      timestamp: new Date(experimentStart + DAY / 2),
      properties: { $feature_flag: "short-form", $feature_flag_response: user % 8 < 4 ? "control" : "test" },
    })),
    ...[0, 2, 4].map((minute) => ({
      event: minute === 0 ? "$pageview" : "item added",
      distinct_id: "shopper-3",
      timestamp: new Date(start + minute * MINUTE),
      properties: { $session_id: session, $browser: "Firefox", $current_url: "https://shop.example.test/", $pathname: "/", price: 12 },
    })),
  ]);

  const element = (id: number, tagName: string, childNodes: unknown[], attributes = {}) => ({ type: 2, id, tagName, attributes, childNodes });
  const items = [
    { type: 4, timestamp: start, data: { href: "https://shop.example.test/", width: 1000, height: 700 } },
    {
      type: 2,
      timestamp: start + 1,
      data: {
        node: { type: 0, id: 1, childNodes: [element(2, "html", [element(3, "head", []), element(4, "body", [element(5, "h1", [{ type: 3, id: 6, textContent: "Shoes for wide feet" }]), element(7, "button", [{ type: 3, id: 8, textContent: "Buy" }])], { style: "font: 20px sans-serif; padding: 40px" })])] },
        initialOffset: { left: 0, top: 0 },
      },
    },
    ...Array.from({ length: 12 }, (_, step) => ({ type: 3, timestamp: start + 5000 + step * 2_000, data: { source: 2, type: 2, id: 7, x: 60 + step * 5, y: 130 } })),
    { type: 6, timestamp: start + 60_000, data: { plugin: "rrweb/console@1", payload: { level: "error", payload: ['"The price is missing"'], trace: [] } } },
    { type: 6, timestamp: start + 61_000, data: { plugin: "rrweb/network@1", payload: { requests: [{ name: "https://shop.example.test/api/cart", entryType: "resource", initiatorType: "fetch", method: "GET", responseStatus: 500, startTime: 61_000, duration: 320, timestamp: start + 61_000 }] } } },
    { type: 5, timestamp: start + 4 * MINUTE, data: { tag: "end", payload: {} } },
  ];
  await send(data, "/s/", [{ event: "$snapshot", properties: { token: data.team.token, distinct_id: "shopper-3", $session_id: session, $window_id: session, $lib: "web", $snapshot_data: items } }]);

  const text = (key: string, stringValue: string) => ({ key, value: { stringValue } });
  const resource = { attributes: [text("service.name", "shop-api")] };
  await send(data, "/i/v1/logs", {
    resourceLogs: [
      {
        resource,
        scopeLogs: [
          {
            logRecords: Array.from({ length: 40 }, (_, line) => ({
              timeUnixNano: nanos(now - line * MINUTE),
              severityText: ["info", "info", "warn", "error"][line % 4],
              body: { stringValue: ["Order received", "Mail sent", "Payment is slow", "Payment failed"][line % 4] },
              attributes: [text("order", `A-${line}`), text("posthogDistinctId", "shopper-3")],
              ...(line === 3 && { traceId: TRACE, spanId: "b7ad6b7169203331" }),
            })),
          },
        ],
      },
    ],
  });
  const at = now - 3 * MINUTE;
  const span = (spanId: string, parentSpanId: string, name: string, from: number, to: number, code: number) => ({
    traceId: TRACE, spanId, parentSpanId, name, kind: 2, startTimeUnixNano: nanos(at + from), endTimeUnixNano: nanos(at + to), status: { code },
  });
  await send(data, "/i/v1/traces", {
    resourceSpans: [{ resource, scopeSpans: [{ spans: [span("b7ad6b7169203331", "", "POST /orders", 0, 420, 2), span("b7ad6b7169203332", "b7ad6b7169203331", "SELECT stock", 20, 90, 1), span("b7ad6b7169203333", "b7ad6b7169203331", "Pay by card", 100, 400, 2)] }] }],
  });

  const insights: Record<string, string> = {};
  const series = [{ kind: "EventsNode", event: "$pageview", name: "$pageview", math: "total" }];
  const dateRange = { date_from: "-14d" };
  const entity = (id: string) => ({ id, name: id, type: "events" });
  const sources = {
    trends: { kind: "TrendsQuery", series, dateRange, breakdownFilter: { breakdown: "$browser", breakdown_type: "event" } },
    funnel: { kind: "FunnelsQuery", series: ["$pageview", "item added", "order completed"].map((event) => ({ kind: "EventsNode", event, name: event })), dateRange },
    retention: { kind: "RetentionQuery", dateRange, retentionFilter: { period: "Day", totalIntervals: 7, targetEntity: entity("$pageview"), returningEntity: entity("$pageview") } },
    paths: { kind: "PathsQuery", dateRange, pathsFilter: { includeEventTypes: ["$pageview", "custom_event"] } },
    stickiness: { kind: "StickinessQuery", series, dateRange, interval: "day" },
    lifecycle: { kind: "LifecycleQuery", series, dateRange, interval: "day" },
  };
  let first: Made = {};
  for (const [name, source] of Object.entries(sources)) {
    const made = await post("insights/", { name: `Shop ${name}`, saved: true, query: { kind: "InsightVizNode", source } });
    insights[name] = made.short_id;
    if (name === "trends") first = made;
  }
  const sql = "SELECT toDate(timestamp) AS day, count() AS visits FROM events WHERE event = '$pageview' GROUP BY day ORDER BY day";
  insights.sql = (await post("insights/", { name: "Shop by SQL", saved: true, query: { kind: "DataVisualizationNode", source: { kind: "HogQLQuery", query: sql }, display: "ActionsLineGraph" } })).short_id;
  const dashboard = await post("dashboards/", {
    name: "Shop overview",
    description: "What we look at every morning.",
    tags: ["shop"],
    tiles: [{ insight: first.id, layouts: { sm: { x: 0, y: 0, w: 6, h: 5 } } }],
  });
  await post(`dashboards/${dashboard.id}/create_text_tile/`, { body: "**Shop** numbers of the last weeks" });
  const sharing = await ask(data, "PATCH", `dashboards/${dashboard.id}/sharing/`, { enabled: true });

  const pro = { type: "person", key: "plan", value: ["pro"], operator: "exact" };
  const flag = await post("feature_flags/", { key: "new-checkout", name: "Checkout on one page", active: true, filters: { groups: [{ properties: [pro], rollout_percentage: 50 }] } });
  const cohort = await post("cohorts/", { name: "Paying customers", filters: { properties: { type: "OR", values: [{ type: "AND", values: [pro] }] } } });
  const action = await post("actions/", { name: "Bought something", steps: [{ event: "order completed" }] });
  await post("annotations/", { content: "New prices", date_marker: new Date(now - 3 * DAY).toISOString(), scope: "project" });
  const metric = await post("experiment_saved_metrics/", { name: "Orders", query: { kind: "ExperimentMetric", metric_type: "mean", source: { kind: "EventsNode", event: "order completed" } } });
  await post("experiment_holdouts/", { name: "Nothing new", filters: [{ properties: [], rollout_percentage: 5 }] });
  const draft = await post("experiments/", { name: "Free delivery", feature_flag_key: "free-delivery" });
  const feature = await post("early_access_feature/", { name: "Dark mode", description: "Easier on the eyes.", stage: "beta" });
  const destination = await post("destinations/", { name: "Orders to the shop", enabled: false, template_id: "webhook", inputs: { url: "https://shop.example.test/orders" }, filters: { events: [{ id: "order completed", name: "order completed", type: "events" }] } });
  const batchExport = await post("batch_exports/", { name: "All events", interval: "day", format: "jsonl", bucket: "exports", region: "eu-central-1", access_key_id: "synthetic", secret_access_key: "synthetic-secret", enabled: false });
  const alert = await post("alerts/", { name: "Many visits", insight: first.id, enabled: true, calculation_interval: "daily", subscribed_users: [data.accounts.userId], config: { type: "TrendsAlertConfig", series_index: 0 }, condition: { type: "absolute_value" }, threshold: { configuration: { type: "absolute", bounds: { upper: 100_000 } } } });
  // As the form for logs makes them.
  const counted = await post("insights/", { name: "Payment errors", query: { kind: "DataVisualizationNode", source: { kind: "HogQLQuery", query: "SELECT count() AS logs FROM logs WHERE timestamp > now() - INTERVAL 5 MINUTE" } } });
  const logAlert = await post("alerts/", {
    name: "Payment errors", insight: counted.id, enabled: true, calculation_interval: "every_15_minutes", subscribed_users: [data.accounts.userId], condition: { type: "absolute_value" },
    threshold: { configuration: { type: "absolute", bounds: { lower: null, upper: 100 } } },
    config: { type: "HogQLAlertConfig", once: true, cooldown_minutes: 0, notify_on_end: true, logs: { filter: { severityLevels: ["error"] }, trigger: { operator: "above", threshold: 100, windowMinutes: 5, datapoints: 1, periods: 1, everyMinutes: 15 } } },
  });
  const subscription = await post("subscriptions/", { insight: first.id, title: "Visits of the week", target_type: "email", target_value: "team@example.test", frequency: "weekly", byweekday: ["monday"], interval: 1, start_date: new Date(now + DAY).toISOString(), send_test_now: false });
  const variable = await post("insight_variables/", { name: "Browser", type: "String", default_value: "Chrome" });
  const playlist = await post("session_recordings/playlists/", { name: "To watch" });
  const rule = await post("logs/sampling_rules/", { name: "No mail logs", enabled: false, rule_type: "severity_sampling", scope_service: "mailer", scope_path_pattern: null, scope_attribute_filters: [], config: { actions: { INFO: { type: "drop" } } } });
  await post("llm_prompts/", { name: "support", prompt: "You help the customers of a shop." });
  await post("error_tracking/rules/suppression_rules/", { filters: { type: "AND", values: [{ type: "event", key: "$exception_types", operator: "exact", value: ["Ignored"] }] } });

  // Issues, recordings and persons come a moment after their events.
  let issue: Made | undefined;
  await expect(async () => {
    const answer = await post("error_tracking/issues/query/", { order_by: "last_seen", date_range: { date_from: "-7d" } });
    issue = list(answer).find((one) => one.name === "TypeError");
    expect(issue).toBeTruthy();
    expect((await data.api.recording(data.team, session)).length).toBeGreaterThan(5);
  }).toPass({ timeout: 60_000 });
  await ask(data, "PUT", `session_recordings/playlists/${playlist.short_id}/recordings/${session}/`, {});
  const event = list(await ask(data, "GET", "event_definitions/?search=order%20completed")).find((one) => one.name === "order completed");
  const property = list(await ask(data, "GET", "property_definitions/?search=price")).find((one) => one.name === "price");
  const [[person]] = (await data.api.query(data.team, "SELECT toString(person_id) FROM events WHERE distinct_id = 'shopper-3' LIMIT 1")) as [[string]];
  return {
    session,
    person,
    issue: issue?.id,
    dashboard: dashboard.id,
    shared: sharing.access_token,
    insight: insights.trends!,
    insights,
    flag: flag.id,
    cohort: cohort.id,
    action: action.id,
    experiment: experiment.id,
    draft: draft.id,
    metric: metric.id,
    survey: survey.id,
    feature: feature.id,
    destination: destination.id,
    batchExport: batchExport.id,
    alert: alert.id,
    logAlert: logAlert.id,
    subscription: subscription.id,
    variable: variable.id,
    playlist: playlist.short_id,
    rule: rule.id,
    event: event?.id,
    property: property?.id,
  };
}
