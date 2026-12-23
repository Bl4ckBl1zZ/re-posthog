// An organisation with a project that has one of each kind of thing.
import { randomBytes, randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { type Accounts, seedAccounts, seedSession, type Sql, type Team } from "../../tools/test/lib/seed.ts";
import { until } from "../../tools/test/lib/stack.ts";
import type { Answer, Client } from "./client.ts";

export interface World {
  /** In all names and texts of this world, so that it can be found in answers. */
  mark: string;
  accounts: Accounts;
  team: Team;
  organization: string;
  owner: Who;
  key: Who;
  /** What goes into an address, by the part before it: `insights/{id}`. Also `user`. */
  ids: Map<string, string>;
}

/** Headers that say who asks. */
export type Who = Record<string, string>;

export const withCookie = (secret: string, origin: string): Who => ({ cookie: `session=${secret}`, origin });
export const withKey = (key: string): Who => ({ authorization: `Bearer ${key}` });

const insight = { kind: "InsightVizNode", source: { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "$pageview" }] } };
const filters = (value: string) => ({ type: "AND", values: [{ type: "event", key: "$exception_types", value, operator: "exact" }] });

/** Things that are made with a `POST` to their list. `ids` are of those before. */
function things(mark: string, ids: Map<string, string>): [string, object][] {
  const name = `${mark} thing`;
  const id = (path: string) => Number(ids.get(path));
  return [
    ["actions", { name, steps: [{ event: "$pageview" }] }],
    ["annotations", { content: name }],
    ["cohorts", { name, is_static: true }],
    ["insight_variables/", { name, type: "String", default_value: mark }],
    ["insights/", { name, query: insight }],
    ["dashboard_templates/", { template_name: name, tiles: [{ type: "TEXT", body: name }] }],
    ["dashboards/", { name, description: mark }],
    ["feature_flags", { key: `${mark}-flag`, name, filters: { groups: [{ properties: [], rollout_percentage: 100 }] } }],
    ["early_access_feature", { name, stage: "beta" }],
    ["experiment_holdouts", { name, filters: [{ rollout_percentage: 5 }] }],
    ["experiment_saved_metrics", { name, query: { kind: "ExperimentMetric", metric_type: "mean", source: { kind: "EventsNode", event: "buy" } } }],
    ["experiments", { name, feature_flag_key: `${mark}-try`, allow_unknown_events: true }],
    ["surveys", { name, type: "popover", questions: [{ type: "open", question: name }] }],
    ["llm_prompts/", { name: `${mark}-prompt`, prompt: name }],
    ["logs/views", { name, filters: {} }],
    ["tracing/views", { name, filters: {} }],
    ["logs/sampling_rules", { name, enabled: false, rule_type: "rate_limit", config: { logs_per_second: 1000 } }],
    ["session_recordings/playlists", { name }],
    ["destinations", { name, template_id: "webhook", enabled: false, inputs: { url: "https://example.com/hook", headers: { "x-secret": mark } } }],
    ["batch_exports", { name, interval: "day", format: "jsonl", bucket: "b", enabled: false, access_key_id: "k", secret_access_key: mark }],
    ["error_tracking/releases", { project: mark, version: "1" }],
    ["error_tracking/rules/grouping_rules", { filters: filters(mark) }],
    ["alerts/", {
      insight: id("insights/{id}"), name, subscribed_users: [], calculation_interval: "daily", condition: { type: "absolute_value" },
      config: { type: "TrendsAlertConfig", series_index: 0 }, threshold: { configuration: { type: "absolute", bounds: { upper: 1e9 } } },
    }],
    ["subscriptions/", {
      insight: id("insights/{id}"), title: name, target_type: "email", target_value: `${mark}@example.test`, frequency: "yearly",
      interval: 1, start_date: "2099-01-01T00:00:00Z",
    }],
    ["scheduled_changes", {
      model_name: "FeatureFlag", record_id: String(id("feature_flags/{id}")), payload: { operation: "update_status", value: false },
      scheduled_at: "2099-01-01T00:00:00Z",
    }],
  ];
}

export async function makeWorld(stack: Sql, client: Client, origin: string, name: string): Promise<World> {
  const mark = `${name}${randomBytes(5).toString("hex")}`;
  const accounts = await seedAccounts(stack, [mark]);
  const [team] = accounts.teams;
  const organization = (await stack.sql(`SELECT organization_id FROM projects WHERE id = ${team.id};`)).trim();
  const owner = withCookie(await seedSession(stack, accounts.userId), origin);
  const ids = new Map<string, string>();
  const world: World = { mark, accounts, team, organization, owner, key: withKey(accounts.apiKey), ids };
  const ask = async (method: string, path: string, body?: object): Promise<any> => {
    const answer = await client.send({
      method, path, headers: { ...owner, ...(body && { "content-type": "application/json" }) }, body: body && JSON.stringify(body),
    });
    if (answer.status < 200 || answer.status > 299) throw new Error(`${method} ${path}: ${answer.status} ${answer.error ?? answer.text.slice(0, 300)}`);
    return answer.text === "" ? undefined : JSON.parse(answer.text);
  };
  const base = `/api/projects/${team.id}/`;

  await send(client, world);
  for (let index = 0; index < things(mark, ids).length; index++) {
    // Again each time, since some need the ids of others.
    const [path, body] = things(mark, ids)[index];
    const made = await ask("POST", base + path, body);
    const list = path.replace(/\/$/, "");
    ids.set(`${list}/{id}`, String(made.id));
    if (made.short_id) ids.set(`${list}/{short_id}`, made.short_id);
    if (path === "llm_prompts/") ids.set("llm_prompts/name/{name}", made.name);
    if (path === "error_tracking/releases") ids.set("error_tracking/releases/hash/{hash_id}", made.hash_id);
  }
  // The kind is part of the address.
  ids.set("error_tracking/rules/{kind}", "grouping_rules");
  ids.set("error_tracking/rules/{kind}/{id}", ids.get("error_tracking/rules/grouping_rules/{id}") ?? "");
  const [dashboard, own] = [ids.get("dashboards/{id}"), ids.get("insights/{id}")];
  await ask("PATCH", `${base}dashboards/${dashboard}/`, { tiles: [{ insight: Number(own) }, { text: { body: mark } }] });
  for (const kind of [`dashboards/${dashboard}`, `insights/${own}`]) await ask("PATCH", `${base}${kind}/sharing`, { enabled: true });
  // Not on the dashboard: strangers ask for that one by its link.
  const password = await ask("POST", `${base}insights/${own}/sharing/passwords`, { note: mark, raw_password: `${mark}-password` });
  ids.set("insights/{id}/sharing/passwords/{password}", String(password.id));
  const chunk = randomUUID();
  await ask("POST", `${base}error_tracking/symbol_sets/bulk_start_upload`, { symbol_sets: [{ chunk_id: chunk, content_length: 5 }] });

  // What comes from events takes a moment.
  const first = async (path: string, field: string, body?: object) =>
    until(`${name}: ${path}`, 90, async () => {
      const answer = await ask(body ? "POST" : "GET", base + path, body);
      const found = (answer.results ?? answer)[0]?.[field];
      return found && String(found);
    });
  ids.set("persons/{id}", await first(`persons?search=${mark}`, "id"));
  ids.set("events/{uuid}", await first("events?event=$pageview", "id"));
  ids.set("ai/events/{uuid}", await first("ai/events/", "uuid"));
  ids.set("ai/traces/{trace_id}", `${mark}-trace`);
  ids.set("session_recordings/{session_id}", await first("session_recordings", "id"));
  ids.set("error_tracking/issues/{id}", await first("error_tracking/issues/query", "id", {}));
  ids.set("error_tracking/symbol_sets/{id}", await first("error_tracking/symbol_sets", "id"));
  ids.set("event_definitions/{id}", await first("event_definitions", "id"));
  ids.set("property_definitions/{id}", await first("property_definitions", "id"));
  ids.set("tracing/spans/trace/{trace_id}", TRACE);
  ids.set("session_recordings/playlists/{short_id}/recordings/{session_id}", ids.get("session_recordings/{session_id}") ?? "");
  ids.set("llm_prompts/resolve/name/{name}", ids.get("llm_prompts/name/{name}") ?? "");
  ids.set("llm_prompts/name/{name}/labels/{label}", "production");
  ids.set("surveys/{id}/responses/{response_id}", randomUUID());
  const recording = `${base}session_recordings/${ids.get("session_recordings/{session_id}")}`;
  ids.set("api/shared_recordings/{token}", (await ask("PATCH", `${recording}/sharing`, { enabled: true })).access_token);
  const shared = await ask("GET", `${base}dashboards/${dashboard}/sharing`);
  ids.set("api/shared/{token}", shared.access_token);
  const board = await ask("GET", `${base}dashboards/${dashboard}/`);
  ids.set("api/shared/{token}/tiles/{tile}", String(board.tiles[0].id));
  // Below the organisation and the user.
  const own_id = async (path: string, list: string, body: object) => {
    const made = await ask("POST", path, body);
    ids.set(list, String(made.id));
  };
  await own_id(`${base}surveys`, "external_surveys/{id}", {
    name: `${mark} page`, type: "external_survey", questions: [{ type: "open", question: "How is it?" }], start_date: new Date(Date.now() - 60_000).toISOString(),
  });
  await own_id(`/api/organizations/${organization}/invites/`, "api/organizations/{organization}/invites/{invite}", {
    target_email: `invited-${mark}@example.test`, send_email: false,
  });
  await own_id(`/api/environments/${team.id}/project_secret_api_keys/`, "project_secret_api_keys/{key}", { label: mark, scopes: ["person:write"] });
  await own_id("/api/personal_api_keys/", "api/personal_api_keys/{id}", { label: mark, scopes: ["insight:read"] });
  const me = await ask("GET", "/api/users/@me/");
  ids.set("user", me.uuid);
  const [session] = await ask("GET", "/api/users/@me/login_sessions/");
  ids.set("api/users/{user}/login_sessions/{session}", session.id);
  return world;
}

const TRACE = "0123456789abcdef0123456789abcdef";

/** Events, a recording, logs and a trace. */
async function send(client: Client, { mark, team }: World) {
  const now = Date.now();
  const session = randomUUID();
  const event = (event: string, properties: object) => ({
    event, uuid: randomUUID(), distinct_id: `${mark}@example.test`, timestamp: new Date(now - 60_000).toISOString(),
    properties: { $session_id: session, mark, $set: { email: `${mark}@example.test`, name: mark }, ...properties },
  });
  const batch = [
    event("$pageview", { $current_url: `https://${mark}.example.test/` }),
    event("$groupidentify", { $group_type: "company", $group_key: mark, $group_set: { name: mark } }),
    event("$exception", { $exception_list: [{ type: mark, value: mark, mechanism: { handled: false } }] }),
    event("$ai_generation", { $ai_trace_id: `${mark}-trace`, $ai_model: "gpt-4o", $ai_input: [{ role: "user", content: mark }], $ai_input_tokens: 1 }),
  ];
  const snapshot = {
    event: "$snapshot", properties: {
      token: team.token, distinct_id: `${mark}@example.test`, $session_id: session, $window_id: session, $lib: "web",
      $snapshot_data: [
        { type: 4, timestamp: now - 60_000, data: { href: `https://${mark}.example.test/`, width: 800, height: 600 } },
        { type: 2, timestamp: now - 59_000, data: { node: { type: 0, childNodes: [], id: 1 }, initialOffset: { left: 0, top: 0 } } },
        { type: 3, timestamp: now - 50_000, data: { source: 2, type: 2, id: 1, x: 1, y: 1 } },
      ],
    },
  };
  const nanos = `${now - 60_000}000000`;
  const attributes = [{ key: "service.name", value: { stringValue: mark } }];
  const log = { timeUnixNano: nanos, severityText: "INFO", body: { stringValue: mark } };
  const span = { traceId: TRACE, spanId: "0123456789abcdef", name: mark, startTimeUnixNano: nanos, endTimeUnixNano: `${now - 59_000}000000` };
  const requests: [string, object][] = [
    ["/batch/", { api_key: team.token, batch }],
    ["/s/", [snapshot]],
    ["/i/v1/logs", { resourceLogs: [{ resource: { attributes }, scopeLogs: [{ logRecords: [log] }] }] }],
    ["/i/v1/traces", { resourceSpans: [{ resource: { attributes }, scopeSpans: [{ spans: [span] }] }] }],
  ];
  for (const [path, body] of requests) {
    const headers = { "content-type": "application/json", ...withKey(team.token) };
    const answer: Answer = await client.send({ method: "POST", path, headers, body: JSON.stringify(body) });
    if (answer.status !== 200) throw new Error(`${path}: ${answer.status} ${answer.text}`);
  }
  await sleep(100);
}

/** The address of a route in a project, with ids of things. Also names what no thing is there for. */
export function address(path: string, place: World, things: World): { path: string; missing: string[] } {
  const missing: string[] = [];
  let own = "";
  // Some work with a slash at the end, but none is called by it.
  const parts = path.split("/").map((part) => {
    const isId = /^\{.*\}$/.test(part);
    const before = own;
    own = own ? `${own}/${part}` : part;
    if (!isId) return part;
    if (["{team_id}", "{project_id}", "{environment}"].includes(part) || (part === "{project}" && before === "api/projects")) {
      own = "";
      return String(place.team.id);
    }
    if (part === "{organization}") return place.organization;
    if (part === "{user}") return things.ids.get("user") ?? "";
    const found = things.ids.get(own) ?? (part === "{token}" ? things.team.token : undefined);
    if (found === undefined) missing.push(own);
    return encodeURIComponent(found ?? "00000000-0000-0000-0000-000000000000");
  });
  return { path: parts.join("/"), missing };
}
