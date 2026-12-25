// An update from an older version: its database, with some of everything, takes the new migrations,
// the app starts, and every answer still has what it had before. What SDKs get must be the same.
//
//   node tests/update/run.ts --from OLD_BINARY --to NEW_BINARY [--fresh] [--hold]
//
// Before the update, the databases are restored once as `restore.sh` did it until v0.2.2: filled
// under another name, and renamed. What still names that other database then fails here.
// `--fresh` leaves this out.
// `--hold` leaves the stack for other tests, and prints its address and a key.
import { copyFileSync, mkdirSync, renameSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { seedAccounts, seedFlags, LOAD_FLAGS } from "../../tools/test/lib/seed.ts";
import { LANE, LANE_DIR, run, Stack, until } from "../../tools/test/lib/stack.ts";

const { values } = parseArgs({
  options: { from: { type: "string" }, to: { type: "string" }, fresh: { type: "boolean", default: false }, hold: { type: "boolean", default: false } },
});
const { from, to, hold } = values;
if (!from || !to) throw new Error("Give --from and --to.");

type Json = Record<string, any>;
const problems: string[] = [];
const problem = (text: string) => {
  problems.push(text);
  console.log(`PROBLEM ${text}`);
};

// The container has this path. A new file under the same name is the new version after a start.
mkdirSync(join(LANE_DIR, "update"), { recursive: true });
const binary = join(LANE_DIR, "update", "analytics");
const install = (path: string) => {
  copyFileSync(path, `${binary}.new`);
  renameSync(`${binary}.new`, binary);
};

install(from);
const stack = await Stack.start({ binary });
let kept = false;
try {
  const accounts = await seedAccounts(stack, ["Main", "Other"]);
  const [team, other] = accounts.teams as [Json, Json];
  const at = `/api/projects/${team["id"]}`;
  await seedFlags(stack, accounts.teams[0]!, LOAD_FLAGS);

  const ask = async (method: string, path: string, body?: unknown, key = accounts.apiKey): Promise<[number, unknown]> => {
    const answer = await fetch(stack.url + path, {
      method,
      headers: { ...(key && { authorization: `Bearer ${key}` }), "content-type": "application/json" },
      ...(body !== undefined && { body: JSON.stringify(body) }),
      signal: AbortSignal.timeout(60_000),
    });
    const text = await answer.text();
    try {
      return [answer.status, JSON.parse(text)];
    } catch {
      return [answer.status, text];
    }
  };
  const make = async (path: string, body: unknown): Promise<Json> => {
    const [status, made] = await ask("POST", `${at}/${path}`, body);
    if (status >= 300) problem(`the old version did not take ${path}: ${status} ${JSON.stringify(made).slice(0, 300)}`);
    return (made ?? {}) as Json;
  };

  const time = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
  const people = Array.from({ length: 20 }, (_, n) => `person-${n}`);
  const events = people.flatMap((distinct_id, n) => [
    { event: "$identify", distinct_id, timestamp: time(300 - n), properties: { $anon_distinct_id: `anonymous-${n}`, $set: { email: `${distinct_id}@example.com`, plan: n % 2 ? "pro" : "free" } } },
    ...["$pageview", "signed up", "paid"].map((event, step) => ({
      event, distinct_id, timestamp: time(200 - n - step),
      properties: { $current_url: `https://example.com/${step}`, $session_id: `session-${n}`, $browser: "Chrome", amount: n, $groups: { company: `company-${n % 3}` } },
    })),
  ]);
  events.push({ event: "$groupidentify", distinct_id: "person-0", timestamp: time(100), properties: { $group_type: "company", $group_key: "company-0", $group_set: { name: "Acme" } } } as never);
  events.push({ event: "$exception", distinct_id: "person-1", timestamp: time(50), properties: { $exception_list: [{ type: "TypeError", value: "x is undefined", mechanism: { handled: false }, stacktrace: { type: "raw", frames: [{ platform: "web:javascript", filename: "https://example.com/a.js", function: "run", lineno: 1, colno: 2, in_app: true }] } }] } } as never);
  events.push({ event: "$ai_generation", distinct_id: "person-2", timestamp: time(40), properties: { $ai_trace_id: "trace-1", $ai_model: "gpt-4o", $ai_provider: "openai", $ai_input_tokens: 100, $ai_output_tokens: 20 } } as never);
  await ask("POST", "/batch/", { api_key: team["token"], batch: events }, "");
  await ask("POST", "/batch/", { api_key: other["token"], batch: [{ event: "elsewhere", distinct_id: "x" }] }, "");
  const count = async (what = "events") => {
    const query = { kind: "HogQLQuery", query: `SELECT count() FROM ${what}` };
    const [, answer] = await ask("POST", `/api/environments/${team["id"]}/query/`, { query, refresh: "force_blocking" });
    return Number((answer as Json)["results"]?.[0]?.[0] ?? 0);
  };
  await until("all events are stored", 60, async () => (await count()) >= events.length);
  // People arrive after their events. A cohort that is counted before counts too few, and is only
  // counted again an hour later.
  await until("all people are stored", 60, async () => (await count("persons WHERE properties.plan = 'pro'")) === 10);

  const trends = { kind: "InsightVizNode", source: { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "$pageview", math: "total" }], dateRange: { date_from: "-7d" } } };
  const dashboard = await make("dashboards/", { name: "Numbers", description: "Of us", tags: ["team"], pinned: true });
  const insight = await make("insights/", { name: "Pages", query: trends, dashboards: [dashboard["id"]], tags: ["team"] });
  const funnel = { kind: "InsightVizNode", source: { kind: "FunnelsQuery", series: ["signed up", "paid"].map((event) => ({ kind: "EventsNode", event })) } };
  await make("insights/", { name: "Funnel", query: funnel });
  await make("insights/", { name: "SQL", query: { kind: "DataVisualizationNode", source: { kind: "HogQLQuery", query: "SELECT event, count() FROM events GROUP BY event" }, chartSettings: {} } });
  const pro = { type: "person", key: "plan", value: ["pro"], operator: "exact" };
  const cohort = await make("cohorts/", { name: "Pro", filters: { properties: { type: "OR", values: [{ type: "AND", values: [pro] }] } } });
  await make("cohorts/", { name: "Two", is_static: true, _create_static_person_ids: [] });
  const action = await make("actions/", { name: "Buys", description: "Pays", tags: ["money"], steps: [{ event: "paid" }] });
  await make("annotations/", { content: "Release", date_marker: time(60), scope: "project" });
  const variants = [{ key: "control", rollout_percentage: 50 }, { key: "test", rollout_percentage: 50 }];
  const flag = await make("feature_flags/", { key: "pro-only", name: "Pro", active: true, filters: { groups: [{ properties: [pro], rollout_percentage: 100 }], payloads: { true: "{\"a\":1}" } } });
  const byCohort = [{ properties: [{ type: "cohort", key: "id", value: cohort["id"] }], rollout_percentage: 100 }];
  await make("feature_flags/", { key: "by-cohort", active: true, filters: { groups: byCohort } });
  await make("feature_flags/", { key: "off", active: false, filters: { groups: [{ properties: [], rollout_percentage: 100 }] } });
  await make("experiments/", { name: "Button", feature_flag_key: "button", parameters: { feature_flag_variants: variants }, start_date: time(400), metrics: [{ kind: "ExperimentMetric", metric_type: "mean", source: { kind: "EventsNode", event: "paid" } }] });
  await make("surveys/", { name: "Opinion", type: "popover", start_date: time(400), linked_flag_id: flag["id"], questions: [{ type: "open", question: "What is missing?" }, { type: "rating", question: "How?", scale: 5, display: "number", lowerBoundLabel: "bad", upperBoundLabel: "good" }] });
  await make("early_access_feature/", { name: "New menu", description: "It is new", stage: "beta" });
  await make("destinations/", { template_id: "webhook", name: "Hook", enabled: false, inputs: { url: "https://example.com/hook" }, filters: { events: [{ id: "paid", type: "events" }] } });
  await make("batch_exports/", { name: "All", interval: "day", format: "parquet", bucket: "b", region: "eu-central-1", prefix: "p", access_key_id: "a", secret_access_key: "s", enabled: false });
  await make("session_recordings/playlists/", { name: "Watch", filters: {} });
  await make("logs/views/", { name: "Bad", filters: { severityLevels: ["error"] } });
  await make("logs/sampling_rules/", { name: "Less", rule_type: "severity_sampling", enabled: true, scope_service: "web", config: { actions: { DEBUG: { type: "drop" }, INFO: { type: "keep" }, WARN: { type: "keep" }, ERROR: { type: "keep" } } } });
  await make("llm_prompts/", { name: "mail", prompt: "Write a mail" });
  await make("insight_variables/", { name: "Country", type: "String", default_value: "de" });
  await make("dashboard_templates/", { template_name: "Mine", dashboard_description: "x", tiles: [], variables: [], tags: [] });
  await make("alerts/", { name: "Few", insight: insight["id"], subscribed_users: [accounts.userId], calculation_interval: "daily", enabled: true, condition: { type: "absolute_value" }, threshold: { configuration: { type: "absolute", bounds: { lower: 1 } } }, config: { type: "TrendsAlertConfig", series_index: 0 } });
  await make("subscriptions/", { title: "Weekly", dashboard: dashboard["id"], target_type: "email", target_value: "a@example.com", frequency: "weekly", interval: 1, start_date: time(1) });

  const token = team["token"];
  const forSdk = async (): Promise<Record<string, unknown>> => {
    const seen: Record<string, unknown> = {};
    const post = async (path: string, body: Json) => (seen[`${path} ${JSON.stringify(body)}`] = await ask("POST", path, body, ""));
    for (const person of ["person-1", "person-2", "stranger"]) {
      for (const path of ["/flags/?v=2", "/flags/?v=1", "/decide/?v=3", "/decide/?v=4"]) {
        await post(path, { api_key: token, distinct_id: person, person_properties: {}, groups: { company: "company-0" } });
      }
    }
    for (const path of [`/array/${token}/config`, `/api/surveys/?token=${token}`, `/api/early_access_features/?token=${token}`]) seen[path] = await ask("GET", path, undefined, "");
    for (const path of ["/api/feature_flag/local_evaluation", "/flags/definitions"]) {
      seen[path] = await ask("GET", `${path}?token=${token}&send_cohorts`, undefined, team["secretKey"]);
    }
    return seen;
  };
  const lists = [
    "dashboards/", `dashboards/${dashboard["id"]}/`, "insights/", `insights/${insight["id"]}/`, "cohorts/", "actions/", `actions/${action["id"]}/`, "annotations/", "feature_flags/", "experiments/", "surveys/",
    "early_access_feature/", "destinations/", "batch_exports/", "session_recordings/playlists/", "logs/views/", "logs/sampling_rules/", "llm_prompts/", "insight_variables/", "dashboard_templates/",
    "alerts/", "subscriptions/", "persons/", "events/?limit=100", "groups/?group_type_index=0", "groups_types/", "event_definitions/", "property_definitions/", "activity_log/", "home/", "members/",
  ];
  const queries: Json[] = [
    trends.source, funnel.source,
    { kind: "HogQLQuery", query: "SELECT event, count(), count(DISTINCT person_id) FROM events GROUP BY event ORDER BY event" },
    { kind: "HogQLQuery", query: "SELECT distinct_id, person.properties.plan FROM events WHERE event = 'paid' ORDER BY distinct_id" },
    { kind: "RetentionQuery", retentionFilter: { period: "Day", totalIntervals: 3 } },
    { kind: "WebOverviewQuery", dateRange: { date_from: "-7d" }, properties: [] },
  ];
  const forPages = async (): Promise<Record<string, unknown>> => {
    const seen: Record<string, unknown> = {};
    for (const path of lists) seen[path] = await ask("GET", `${at}/${path}`);
    for (const query of queries) {
      const [status, answer] = await ask("POST", `/api/environments/${team["id"]}/query/`, { query, refresh: "force_blocking" });
      seen[`query ${JSON.stringify(query).slice(0, 90)}`] = [status, { results: (answer as Json)["results"] }];
    }
    for (const path of ["/api/users/@me/", "/api/personal_api_keys/", `/api/environments/${team["id"]}/`, `${at}/`, "/api/organizations/@current/"]) seen[path] = await ask("GET", path);
    return seen;
  };
  const whyNot = async (cohort: unknown) => {
    const { filters: _, created_by: __, ...rest } = cohort as Json;
    const log = (await stack.logs("app", 400)).split("\n").filter((line) => /cohort|ERROR/i.test(line));
    return [JSON.stringify(rest), ...log.slice(0, 10)].join("\n");
  };
  if (!values.fresh) {
    await stack.stopApp();
    // One statement after the other, by hand: the script of today does more than the older ones did.
    await stack.clickhouse("BACKUP DATABASE analytics TO File('/backups/once/')");
    await stack.clickhouse("RESTORE DATABASE analytics AS analytics_new FROM File('/backups/once/')");
    await stack.clickhouse("RENAME DATABASE analytics TO analytics_before; RENAME DATABASE analytics_new TO analytics;");
    const psql = "psql -qX -v ON_ERROR_STOP=1 -U analytics -d postgres -c";
    await run("docker", ["exec", `${LANE}-test-postgres`, "bash", "-ec", `set -o pipefail
      ${psql} 'CREATE DATABASE analytics_new'
      pg_dump -Fc -U analytics analytics | pg_restore -U analytics -d analytics_new --no-owner --exit-on-error
      ${psql} 'ALTER DATABASE analytics RENAME TO analytics_before'
      ${psql} 'ALTER DATABASE analytics_new RENAME TO analytics'`]);
    await stack.startService("app");
    await stack.ready("app", 120);
    console.log("the databases were restored once");
  }
  // The cohorts are counted by a job.
  let counted: unknown;
  await until("the cohort is counted", 60, async () => {
    counted = (await ask("GET", `${at}/cohorts/${cohort["id"]}/`))[1];
    return (counted as Json)["count"] === 10;
  }).catch(async (error: Error) => problem(`the old version: ${error.message}: ${await whyNot(counted)}`));
  const before = { sdk: await forSdk(), pages: await forPages() };
  for (const [path, answer] of Object.entries({ ...before.sdk, ...before.pages })) {
    const [status, body] = answer as [number, unknown];
    if (status >= 300) console.log(`note: the old version answered ${status} to ${path}: ${JSON.stringify(body).slice(0, 200)}`);
  }

  await stack.stopApp();
  install(to);
  const began = Date.now();
  await stack.startService("app");
  await stack.ready("app", 120).catch(async (error: Error) => {
    console.error(await stack.logs("app", 60));
    throw error;
  });
  console.log(`time: the new version was ready after ${((Date.now() - began) / 1000).toFixed(1)} s`);
  console.log(`migrations: ${(await stack.sql("SELECT count(*) || ', the last is ' || max(version) FROM _sqlx_migrations WHERE success;")).trim()}`);

  /** What was there before has to be there still. New fields may come. The surveys of a flag
   * were always empty before v0.2.0. The queries of this test count as uses of their events. */
  const CHANGES = /(_at|last_used|last_seen|is_calculating|next_|seconds|age|version|clickhouse|timings|requestId|hogql|last_refresh|surveys|query_usage_30_day)$/;
  const compare = (place: string, old: unknown, now: unknown, exact: boolean): void => {
    if (typeof old !== "object" || old === null || typeof now !== "object" || now === null) {
      if (old !== now) problem(`${place}: was ${JSON.stringify(old)?.slice(0, 150)}, is ${JSON.stringify(now)?.slice(0, 150)}`);
      return;
    }
    if (Array.isArray(old) && Array.isArray(now) && old.length !== now.length) {
      problem(`${place}: had ${old.length} entries, has ${now.length}`);
      return;
    }
    for (const [key, value] of Object.entries(old)) {
      if (/^(requestId|request_id|evaluatedAt|evaluated_at)$/.test(key) || (!exact && CHANGES.test(key))) continue;
      if (!(key in now)) problem(`${place}.${key} is gone, it was ${JSON.stringify(value)?.slice(0, 100)}`);
      else compare(`${place}.${key}`, value, (now as Json)[key], exact);
    }
    if (exact) for (const key of Object.keys(now)) if (!(key in old)) problem(`${place}.${key} is new for SDKs: ${JSON.stringify((now as Json)[key])?.slice(0, 100)}`);
  };
  compare("sdk", before.sdk, await forSdk(), true);
  compare("pages", before.pages, await forPages(), false);

  // It also takes new things.
  await ask("POST", "/batch/", { api_key: token, batch: [{ event: "after the update", distinct_id: "person-1" }] }, "");
  await until("an event after the update is stored", 60, async () => (await count()) > events.length);
  const visits = Array.from({ length: 30 }, (_, n) => ({
    event: "$pageview", distinct_id: `person-${n % 20}`, timestamp: time(n),
    // Some go on with a session from before.
    properties: { $session_id: n % 2 ? `session-${n}` : `later-${n}`, $current_url: "https://example.com/later" },
  }));
  await ask("POST", "/batch/", { api_key: token, batch: visits }, "");
  await until("events with sessions are stored after the update", 60, async () => (await count()) > events.length + visits.length);
  // The job that makes sessions again runs every five minutes.
  await stack.sql("INSERT INTO jobs (kind) VALUES ('persons.keep_sessions');");
  const sessionsOf = (from: string) => `(SELECT arraySort(groupArray((team_id, key, first, last))) FROM (${from}))`;
  await until("the sessions are those of the events", 120, async () => (await stack.analytics(`SELECT
    (SELECT count() FROM sessions_ready) > 0 AND (SELECT count() FROM sessions_changed) = 0 AND
    ${sessionsOf("SELECT team_id, cityHash64(session_id) AS key, min(timestamp) AS first, max(timestamp) AS last FROM events FINAL WHERE session_id != '' GROUP BY team_id, key")} =
    ${sessionsOf("SELECT team_id, session_key AS key, min(started_at) AS first, max(ended_at) AS last FROM sessions GROUP BY team_id, key")}`)).trim() === "1")
    .catch((error: Error) => problem(error.message));
  const second = await make("cohorts/", { name: "Later", filters: { properties: { type: "OR", values: [{ type: "AND", values: [pro] }] } } });
  for (const { id } of [second, cohort] as Json[]) {
    let now: unknown;
    await until(`cohort ${id} is counted after the update`, 150, async () => {
      now = (await ask("GET", `${at}/cohorts/${id}/`))[1];
      return (now as Json)["count"] === 10;
    }).catch(async (error: Error) => problem(`${error.message}: ${await whyNot(now)}`));
  }
  await make("feature_flags/", { key: "later", active: true, filters: { groups: [{ properties: [], rollout_percentage: 100 }] } });

  if (hold) {
    kept = true;
    console.log(`HOLD ${stack.url} ${accounts.apiKey} ${team["id"]}`);
  } else {
    // An updated database and a new one have the same tables.
    const updated = (await stack.schema()).split("\n");
    await stack.stopApp();
    await stack.emptyDatabases();
    await stack.startService("app");
    await stack.ready("app", 120);
    const fresh = (await stack.schema()).split("\n");
    const only = (a: string[], b: string[]) => a.filter((line) => !b.includes(line));
    for (const line of only(updated, fresh)) problem(`only after an update: ${line}`);
    for (const line of only(fresh, updated)) problem(`only when new: ${line}`);
  }
  // The container of the test has no certificates of the authorities.
  const log = (await stack.logs("app", 4000)).split("\n").filter((line) => /ERROR|panicked|stored without their sessions/.test(line) && !/UnknownIssuer/.test(line));
  for (const line of log.slice(0, 20)) problem(`log: ${line.slice(0, 400)}`);
} finally {
  if (!kept) await Stack.clean();
}
console.log(problems.length === 0 ? "update: ok" : `update: ${problems.length} problems`);
process.exitCode = problems.length === 0 ? 0 : 1;
