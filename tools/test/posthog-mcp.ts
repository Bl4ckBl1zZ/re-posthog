// Calls every tool that only reads, of PostHog's own MCP server in front of our app, and then of
// our own `/mcp`. A tool passes if it answers, or says which product is not here.
//
//   node tools/test/posthog-mcp.ts --url http://127.0.0.1:8000 --key phx_... --team 1 [--repo DIR]
//
// `--key` is a personal API key with all scopes, for a project that may get test data. PostHog's
// server is built with Docker from `--repo`, PostHog's source at the commit below; the build takes
// some minutes. Without `--repo` only our own server is asked. The report goes to standard
// output, and the exit code is 1 if a tool failed.
import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { parseArgs } from "node:util";

const COMMIT = "91bf421c3992a75773e7b2a5194978f76b57fa22";
const IMAGE = `posthog-mcp:${COMMIT.slice(0, 12)}`;
const NAMES = { server: "test-posthog-mcp", redis: "test-posthog-mcp-redis" };
const [PORT, REDIS_PORT] = [23001, 26379];
const AT_ONCE = 6;

const { values } = parseArgs({
  options: {
    url: { type: "string", default: "http://127.0.0.1:8000" },
    key: { type: "string" },
    team: { type: "string", default: "1" },
    repo: { type: "string" },
    only: { type: "string" },
  },
});
const { url, repo, only } = values;
const key = values.key ?? process.env["POSTHOG_KEY"] ?? "";
const team = Number(values.team);
if (key === "") throw new Error("Give a key with --key.");

interface Schema {
  type?: string | string[];
  properties?: Record<string, Schema>;
  required?: string[];
  enum?: unknown[];
  const?: unknown;
  default?: unknown;
  anyOf?: Schema[];
  oneOf?: Schema[];
  items?: Schema;
  minItems?: number;
  format?: string;
  $ref?: string;
}
interface Tool {
  name: string;
  inputSchema: Schema & { $defs?: Record<string, Schema>; definitions?: Record<string, Schema> };
  annotations?: { readOnlyHint?: boolean };
}
type Json = Record<string, any>;

async function api(method: string, path: string, body?: Json): Promise<Json> {
  const answer = await fetch(url + path, {
    method,
    headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
    ...(body && { body: JSON.stringify(body) }),
    signal: AbortSignal.timeout(30_000),
  });
  const text = await answer.text();
  if (!answer.ok) throw new Error(`${method} ${path}: ${answer.status} ${text.slice(0, 300)}`);
  return text === "" ? {} : (JSON.parse(text) as Json);
}

/** One of each thing, so that tools which show one have something to show. */
async function samples(): Promise<Record<string, unknown>> {
  const name = `mcp-${Date.now()}`;
  const at = `/api/projects/${team}`;
  const { api_token } = await api("GET", `/api/environments/${team}/`);
  const event = { event: "mcp_test", distinct_id: name, properties: { plan: "pro", $set: { email: `${name}@example.com` } } };
  await api("POST", "/batch/", { api_key: api_token, batch: [event] });
  const query = { kind: "InsightVizNode", source: { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "mcp_test" }] } };
  const groups = [{ properties: [], rollout_percentage: 0 }];
  const flag = await api("POST", `${at}/feature_flags`, { key: name, active: false, filters: { groups } });
  const insight = await api("POST", `${at}/insights/`, { name, query });
  const dashboard = await api("POST", `${at}/dashboards/`, { name });
  const cohort = await api("POST", `${at}/cohorts/`, { name, is_static: true });
  const action = await api("POST", `${at}/actions/`, { name, steps: [{ event: "mcp_test" }] });
  const note = await api("POST", `${at}/annotations/`, { content: name, date_marker: new Date().toISOString() });
  const questions = [{ type: "open", question: "What is missing?" }];
  const survey = await api("POST", `${at}/surveys`, { name, type: "popover", questions });
  const metric = { kind: "ExperimentMetric", uuid: "00000000-0000-4000-8000-0000000000aa", metric_type: "mean", source: { kind: "EventsNode", event: "mcp_test" } };
  // Without one of these, only its own tools have nothing to show.
  const attempt = (path: string, body: Json) =>
    api("POST", `${at}/${path}`, body).catch((error: Error): Json => (console.log(`no sample: ${error.message}`), {}));
  const experiment = await attempt("experiments/", { allow_unknown_events: true, name, feature_flag_key: `${name}-experiment`, metrics: [metric] });
  if (experiment["id"]) await attempt(`experiments/${experiment["id"]}/launch/`, {});
  const playlist = await attempt("session_recordings/playlists/", { name, filters: {} });
  const template = await attempt("dashboard_templates/", { template_name: name, dashboard_description: "x", tiles: [], variables: [], tags: [] });
  // A trend with enough values for a detector.
  const daily = await attempt("insights/", { name: `${name}-daily`, query: { ...query, source: { ...query.source, interval: "day", dateRange: { date_from: "-60d" } } } });
  // The event can take a moment.
  let person: Json | undefined;
  for (let tries = 0; !person && tries < 60; tries += 1) {
    person = (await api("GET", `${at}/persons/?distinct_id=${name}`))["results"]?.[0];
    if (!person) await new Promise((done) => setTimeout(done, 500));
  }
  const of = { flag, insight, dashboard, cohort, action, note, survey, person };
  const ids = Object.entries(of).map(([kind, one]) => [kind, one?.["id"]]);
  const other = { experiment: experiment["id"], playlist: playlist["short_id"], template: template["id"], daily: daily["id"], metric: metric.uuid };
  return { ...Object.fromEntries(ids), ...other, name, short: insight["short_id"] };
}

/** The kind of thing that a tool is about, for an argument that is only called `id`. */
const ABOUT: [RegExp, string][] = [
  [/flag/, "flag"],
  [/dashboard-template/, "template"],
  [/dashboard/, "dashboard"],
  [/insight/, "insight"],
  [/experiment-(?!holdout|saved)/, "experiment"],
  [/cohort/, "cohort"],
  [/action/, "action"],
  [/annotation/, "note"],
  [/survey/, "survey"],
  [/person/, "person"],
];

const steps = (event = "mcp_test") => ({ kind: "EventsNode", event, name: event, math: "total" });
const range = { date_from: "-7d", date_to: null };
const hour = { date_from: "-1h", date_to: null };
const day = () => new Date().toISOString().slice(0, 10);
const retention = { targetEntity: { id: "mcp_test", type: "events" }, returningEntity: { id: "mcp_test", type: "events" }, period: "Day", totalIntervals: 7 };
const SOURCES: Record<string, Json> = {
  trends: { kind: "TrendsQuery", series: [steps()], dateRange: range },
  funnel: { kind: "FunnelsQuery", series: [steps(), steps("$pageview")], dateRange: range },
  lifecycle: { kind: "LifecycleQuery", series: [steps()], dateRange: range },
  stickiness: { kind: "StickinessQuery", series: [steps()], dateRange: range },
  retention: { kind: "RetentionQuery", retentionFilter: retention, dateRange: range },
  paths: { kind: "PathsQuery", pathsFilter: { includeEventTypes: ["custom_event"] }, dateRange: range },
};
const vitals = { metric: "LCP", percentile: "p75", thresholds: [2500, 4000] };
const logFilters = { severityLevels: ["error"], serviceNames: ["web"] };

/** What a schema does not say: arguments that make sense. Only those that the tool has are sent. */
const ARGUMENTS: Record<string, (made: Record<string, unknown>) => Json> = {
  ...Object.fromEntries(
    Object.entries(SOURCES).flatMap(([name, source]): [string, () => Json][] => [
      [`query-${name}`, () => source],
      [`query-${name}-actors`, () => ({ source, day: name === "stickiness" ? 1 : day(), status: "new", funnelStep: 1, interval: 0 })],
    ]),
  ),
  "query-run": () => ({ query: SOURCES["trends"] }),
  "query-events": () => ({ select: ["event", "timestamp"] }),
  "query-web-stats": () => ({ breakdownBy: "Page", properties: [] }),
  "query-web-vitals": () => vitals,
  "read-data-schema": () => ({ query: { kind: "events" } }),
  "generate-app-url": () => ({ url: "/insights" }),
  "alert-simulate": (made) => ({ insight: made["daily"], detector_config: { type: "zscore", threshold: 0.95, window: 14 } }),
  "apm-attribute-breakdown": () => ({ query: { dateRange: hour, serviceNames: ["web"], breakdownKey: "http.route", breakdownType: "span_attribute" } }),
  "apm-attribute-values-list": () => ({ key: "http.route" }),
  "apm-spans-tree": () => ({ query: { dateRange: hour, serviceName: "web", spanName: "GET /" } }),
  "dashboard-insights-run": (made) => ({ id: made["dashboard"] }),
  "dashboard-templates-retrieve": (made) => ({ id: made["template"] }),
  "session-recording-playlist-get": (made) => ({ short_id: made["playlist"] }),
  "experiment-calculate-running-time": () => ({ metric_type: "funnel", baseline_value: 0.1, minimum_detectable_effect: 10, exposure_rate_per_day: 100 }),
  "error-tracking-symbol-sets-retrieve": () => ({ id: "00000000-0000-4000-8000-000000000001" }),
  "error-tracking-symbol-sets-download-retrieve": () => ({ id: "00000000-0000-4000-8000-000000000001" }),
  "experiment-timeseries-results": (made) => ({ metric_uuid: made["metric"], fingerprint: "x" }),
  "external-data-sync-logs": () => ({ schema_id: "00000000-0000-4000-8000-000000000001" }),
  "feature-flags-bulk-keys-retrieve": (made) => ({ ids: [made["flag"]] }),
  "feature-flags-test-evaluation-create": (made) => ({ distinct_id: made["name"] }),
  "logs-alerts-simulate-create": () => ({ filters: logFilters, threshold_count: 10, threshold_operator: "above", window_minutes: 5, date_from: "-24h" }),
  "logs-anomalies-scan": () => ({ serviceName: "web", dateRange: { date_from: "-1d" } }),
  "logs-anomalies-series-bands": () => ({ serviceName: "web", dateRange: { date_from: "-1d" } }),
  "logs-attribute-values-list": () => ({ key: "http.route" }),
  "logs-context": () => ({ query: { anchor: { traceId: "5b8efff798038103d269b633813fc60c" }, dateRange: hour } }),
  "logs-facet-values-create": () => ({ query: { facetField: "service_name", dateRange: hour } }),
  "logs-group-by": () => ({ query: { dateRange: hour, groupBys: [{ key: "severity_text", source: "column" }] } }),
};

function valueOf(tool: Tool, name: string, schema: Schema, made: Record<string, unknown>, depth = 0): unknown {
  const kind = ABOUT.find(([word]) => word.test(name) || (/^(id|uuid|short_id)$/.test(name) && word.test(tool.name)))?.[1];
  const known: Record<string, unknown> = {
    project_id: team,
    team_id: team,
    distinct_id: made["name"],
    insightId: made["short"],
    short_id: made["short"],
    flag_key: made["name"],
    key: "plan",
    eventName: "mcp_test",
    event_name: "mcp_test",
    event: "mcp_test",
    propertyName: "plan",
    query: tool.name === "execute-sql" ? "SELECT event, count() FROM events GROUP BY event LIMIT 5" : undefined,
  };
  if (known[name] !== undefined && schema.type !== "object" && schema.type !== "array" && depth === 0) return known[name];
  const isText = schema.type === "string" || (Array.isArray(schema.type) && schema.type.includes("string"));
  if (/id$/i.test(name) && kind && made[kind] !== undefined) return isText ? String(made[kind]) : made[kind];
  const defs = { ...tool.inputSchema.$defs, ...tool.inputSchema.definitions };
  if (schema.$ref) schema = defs[schema.$ref.split("/").pop() ?? ""] ?? {};
  if (schema.const !== undefined) return schema.const;
  if (schema.default !== undefined && schema.default !== null) return schema.default;
  if (schema.enum) return schema.enum[0];
  const choice = (schema.anyOf ?? schema.oneOf)?.find((one) => one.type !== "null");
  if (choice) return valueOf(tool, name, choice, made, depth + 1);
  const type = Array.isArray(schema.type) ? schema.type.find((one) => one !== "null") : schema.type;
  if (type === "object") return depth > 6 ? {} : argumentsOf(tool, schema, made, depth + 1);
  if (type === "array") return schema.items && (schema.minItems ?? 0) > 0 ? Array.from({ length: schema.minItems ?? 0 }, () => valueOf(tool, name, schema.items ?? {}, made, depth + 1)) : [];
  if (type === "integer" || type === "number") return 1;
  if (type === "boolean") return false;
  if (schema.format === "uuid" || /uuid|_id$|Id$/.test(name)) return "00000000-0000-4000-8000-000000000001";
  if (schema.format === "email" || name === "to") return "someone@example.com";
  if (schema.format === "date-time" || /date|time|after|before|From$|To$|_start$|_end$/.test(name)) return "2026-01-01T00:00:00Z";
  return "mcp_test";
}

/** Only what is needed: the rest is optional for a reason. */
function argumentsOf(tool: Tool, schema: Schema, made: Record<string, unknown>, depth = 0): Json {
  const needed = (schema.required ?? []).map((name) => [name, valueOf(tool, name, schema.properties?.[name] ?? {}, made, depth)]);
  const better = depth === 0 ? Object.entries(ARGUMENTS[tool.name]?.(made) ?? {}) : [];
  const known = better.filter(([name]) => schema.properties?.[name] !== undefined);
  return Object.fromEntries([...needed, ...known]) as Json;
}

/** Messages of a version that both servers know. PostHog's keeps a session, ours has none. */
class Client {
  address: string;
  session: string | undefined;
  constructor(address: string) {
    this.address = address;
  }

  async send(method: string, params: Json, id: number | undefined = 1): Promise<Json> {
    const answer = await fetch(this.address, {
      method: "POST",
      headers: {
        authorization: `Bearer ${key}`,
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
        "mcp-protocol-version": "2025-06-18",
        // Single tools and not the one that calls all others.
        "x-posthog-mcp-mode": "tools",
        "x-posthog-project-id": String(team),
        ...(this.session && { "mcp-session-id": this.session }),
      },
      body: JSON.stringify({ jsonrpc: "2.0", method, params, ...(id !== undefined && { id }) }),
      signal: AbortSignal.timeout(60_000),
    });
    this.session ??= answer.headers.get("mcp-session-id") ?? undefined;
    const text = await answer.text();
    if (!answer.ok) throw new Error(`${method}: ${answer.status} ${text.slice(0, 300)}`);
    if (text === "") return {};
    if (!answer.headers.get("content-type")?.includes("event-stream")) return JSON.parse(text) as Json;
    const events = text.split(/\r?\n\r?\n/).map((event) =>
      event
        .split(/\r?\n/)
        .filter((line) => line.startsWith("data:"))
        .map((line) => line.slice(5))
        .join("\n"),
    );
    const messages = events.filter((event) => event.trim() !== "").map((event) => JSON.parse(event) as Json);
    return messages.find((message) => message["id"] === id) ?? {};
  }

  async open(): Promise<void> {
    const about = { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test", version: "1" } };
    await this.send("initialize", about);
    await this.send("notifications/initialized", {}, undefined);
  }

  async tools(): Promise<Tool[]> {
    const tools: Tool[] = [];
    let cursor: string | undefined;
    do {
      const { result, error } = await this.send("tools/list", cursor ? { cursor } : {});
      if (error) throw new Error(JSON.stringify(error));
      tools.push(...(result.tools as Tool[]));
      cursor = result.nextCursor as string | undefined;
    } while (cursor);
    return tools;
  }
}

type Outcome = "works" | "no such product" | "nothing to show" | "arguments" | "FAILED";

/** An id that was made up is not found, and that is right. */
function judge(tool: Tool, asked: Json, answer: Json): [Outcome, string] {
  const text = answer["error"] ? JSON.stringify(answer["error"]) : (answer["result"]?.content?.[0]?.text ?? "");
  if (!answer["error"] && answer["result"]?.isError !== true) return ["works", ""];
  if (/product_not_available|This server does not have|Destinations of this server have no code/.test(text)) return ["no such product", text];
  const hasMadeUp = /00000000-0000-4000|5b8efff798038103|"mcp_test"|:1[,}]/.test(JSON.stringify(asked));
  if (/not[ _]found|404/i.test(text) && hasMadeUp && /not_found|Not found\./.test(text)) return ["nothing to show", text];
  if (/validation_error|invalid_input|-32602|Invalid/.test(text)) return ["arguments", text];
  return ["FAILED", text || tool.name];
}

async function check(title: string, address: string, made: Record<string, unknown>): Promise<number> {
  const client = new Client(address);
  await client.open();
  const all = await client.tools();
  const reads = all.filter((tool) => tool.annotations?.readOnlyHint === true && (!only || tool.name.includes(only)));
  const found: [string, Outcome, string][] = [];
  const queue = [...reads];
  const work = async () => {
    for (let tool = queue.shift(); tool; tool = queue.shift()) {
      // They would open an account elsewhere or change what the next calls see.
      if (/^(switch-|exec|debug-)/.test(tool.name)) continue;
      const asked = argumentsOf(tool, tool.inputSchema, made);
      const answer = await client.send("tools/call", { name: tool.name, arguments: asked }).catch((error: Error) => ({ error: error.message }));
      const [outcome, text] = judge(tool, asked, answer);
      found.push([tool.name, outcome, text.replace(/\s+/g, " ").slice(0, 600)]);
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, work));
  found.sort(([a], [b]) => a.localeCompare(b));
  const count = (outcome: Outcome) => found.filter((one) => one[1] === outcome).length;
  console.log(`\n## ${title}: ${all.length} tools, ${found.length} called`);
  for (const outcome of ["works", "no such product", "nothing to show", "arguments", "FAILED"] as const) {
    console.log(`${outcome}: ${count(outcome)}`);
  }
  for (const [name, outcome, text] of found) if (outcome !== "works") console.log(`${outcome.padEnd(16)} ${name}: ${text}`);
  if (found.length === 0) throw new Error("No tool was called.");
  return count("FAILED");
}

const docker = (...args: string[]) => execFileSync("docker", args, { stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" });

async function start(source: string): Promise<void> {
  const commit = execFileSync("git", ["-C", source, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
  if (commit !== COMMIT) throw new Error(`${source} is at ${commit}, and not at ${COMMIT}.`);
  docker("build", "-q", "-f", `${source}/services/mcp/Dockerfile`, "-t", IMAGE, source);
  stop();
  docker("run", "-d", "--rm", "--name", NAMES.redis, "--network", "host", "redis:8-alpine", "redis-server", "--port", String(REDIS_PORT), "--bind", "127.0.0.1");
  const env = {
    HOST: "127.0.0.1",
    PORT: String(PORT),
    REDIS_URL: `redis://127.0.0.1:${REDIS_PORT}`,
    POSTHOG_API_BASE_URL: url,
    MCP_APPS_BASE_URL: `http://127.0.0.1:${PORT}`,
    // For tools that ask before they do something. It is only for this run.
    MCP_SIGNED_STATE_KEY: randomBytes(32).toString("hex"),
  };
  const pairs = Object.entries(env).flatMap(([name, value]) => ["-e", `${name}=${value}`]);
  docker("run", "-d", "--rm", "--name", NAMES.server, "--network", "host", ...pairs, IMAGE);
  for (let tries = 0; tries < 60; tries += 1) {
    // Any answer will do: it listens.
    if (await fetch(`http://127.0.0.1:${PORT}/`).catch(() => null)) return;
    await new Promise((done) => setTimeout(done, 500));
  }
  throw new Error(`PostHog's server did not start:\n${docker("logs", NAMES.server)}`);
}

function stop(): void {
  for (const name of Object.values(NAMES)) {
    try {
      execFileSync("docker", ["rm", "-f", name], { stdio: "ignore" });
    } catch {
      // It was not there.
    }
  }
}

let failed = 0;
try {
  const made = await samples();
  if (repo) {
    await start(repo);
    failed += await check("PostHog's MCP server", `http://127.0.0.1:${PORT}/mcp`, made);
  }
  failed += await check("Our own", `${url}/mcp?tools=all&readonly=true&project_id=${team}`, made);
} finally {
  if (repo) stop();
}
process.exitCode = failed === 0 ? 0 : 1;
