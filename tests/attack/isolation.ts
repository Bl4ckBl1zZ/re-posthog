// Two organisations with one of each kind of thing. Everything of the first is asked for with the rights of the
// second, and named inside of its requests. Nothing may be read or changed.
import type { ComposeStack } from "../../tools/test/lib/compose.ts";
import type { Answer, Client, Sent } from "./client.ts";
import type { Route, Routes } from "./routes.ts";
import { address, type Who, type World } from "./world.ts";

export interface Isolation {
  asked: number;
  problems: string[];
  /** Kinds of ids that no thing was made for. */
  missing: string[];
  /** Asks for the things of `b` with their own rights, and gives the routes that answer as they did to others:
      nothing is proven about those. For the end, as it uses up `b`. */
  unproven(): Promise<string[]>;
}

const REFUSED = [400, 401, 403, 404, 405, 409, 415, 422];
/** Work for things that were deleted too, so they are empty for those of others. */
const HISTORY = /\/(activity|deliveries|runs|calculation_history|archived-response-uuids)\/?$/;
/** Change in the background, by themselves. */
const RESTLESS = ["jobs", "person_outbox", "error_issue_counts"];

/** One line for each table with rows of the world. */
async function fingerprint(stack: ComposeStack, { team, organization }: World): Promise<Map<string, string>> {
  const value = `CASE column_name WHEN 'organization_id' THEN '${organization}' ELSE '${team.id}' END`;
  const text = await stack.sql(`
    SELECT format('SELECT %L, count(*), md5(coalesce(string_agg(t::text, '','' ORDER BY t::text), '''')) FROM %I t WHERE %I::text = %L',
      c.table_name || '.' || column_name, c.table_name, column_name, ${value})
    FROM information_schema.columns c JOIN information_schema.tables t USING (table_schema, table_name)
    WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE'
      AND column_name IN ('team_id', 'project_id', 'organization_id') ORDER BY 1 \\gexec
  `);
  const lines = text.trim().split("\n").map((line) => line.split("|"));
  const own = lines.filter(([name, count]) => count !== "0" && !RESTLESS.includes(name.split(".")[0]));
  return new Map(own.map(([name, count, hash]) => [name, `${count} rows, ${hash}`]));
}

/** Rows of the project in each table of ClickHouse, each once. */
async function events(stack: ComposeStack, { team }: World): Promise<Map<string, number>> {
  const tables = (await stack.clickhouse(`SELECT name, engine FROM system.tables WHERE database = 'analytics' AND engine LIKE '%MergeTree'
    AND name IN (SELECT table FROM system.columns WHERE database = 'analytics' AND name = 'team_id') ORDER BY name FORMAT TSV`)).trim().split("\n");
  const counts = tables.map((line) => line.split("\t")).map(([name, engine]) =>
    `SELECT '${name}', count() FROM analytics.${name}${engine === "MergeTree" ? "" : " FINAL"} WHERE team_id = ${team.id}`);
  const text = await stack.clickhouse(`${counts.join(" UNION ALL ")} FORMAT TSV`);
  return new Map(text.trim().split("\n").map((line) => line.split("\t")).map(([name, count]) => [name, Number(count)]));
}

/** Work that waits and takes something away from the project. */
const deletions = async (stack: ComposeStack, { team }: World) =>
  (await stack.sql(`SELECT kind || ' ' || payload FROM jobs WHERE kind ~ 'delet|erase|remove' AND '${team.id}' IN (payload->>'team', payload->>'team_id', payload->>'project_id') ORDER BY 1;`)).trim();

/** The answer without what was sent, which may come back in an error or in the name of a new thing. */
function withoutEcho(answer: string, { path, body }: Sent): string {
  const sent = path.split(/[/?&=]/).map(decodeURIComponent);
  const collect = (value: unknown) => {
    if (typeof value === "string") sent.push(value);
    else if (value && typeof value === "object") for (const [key, inner] of Object.entries(value)) [key, inner].forEach(collect);
  };
  if (body) collect(JSON.parse(String(body)));
  // The longest first, as one can be a part of another.
  const all = [...new Set(sent)].filter((text) => text.length > 3).sort((x, y) => y.length - x.length);
  return all.reduce((text, one) => text.replaceAll(JSON.stringify(one).slice(1, -1), "…").replaceAll(one, "…"), answer);
}

/** For routes that refuse the example for its form, about things of the same world as the address. */
function bodies(things: World): Record<string, object> {
  const tile = Number(things.ids.get("api/shared/{token}/tiles/{tile}"));
  const [dashboard, insight] = [Number(things.ids.get("dashboards/{id}")), Number(things.ids.get("insights/{id}"))];
  const on = "POST /api/projects/{team_id}/dashboards/{id}/";
  return {
    "PATCH /api/projects/{team_id}/dashboards/{id}/move_tile/": { to_dashboard: dashboard, tile: { id: tile } },
    "PATCH /api/projects/{team_id}/groups_types/update_metadata": [{ group_type_index: 0, name_singular: "stolen" }],
    "POST /api/projects/{team_id}/error_tracking/issues/{id}/merge": { ids: [things.ids.get("error_tracking/issues/{id}")] },
    "POST /api/projects/{team_id}/persons/{id}/merge": { ids: [things.ids.get("persons/{id}")] },
    "POST /api/projects/{team_id}/llm_prompts/name/{name}/duplicate/": { new_name: "stolen" },
    "PATCH /api/projects/{team_id}/persons/{id}": { properties: { stolen: true } },
    "POST /api/projects/{team_id}/persons/{id}/update_property": { key: "stolen", value: true },
    [`${on}add_insight/`]: { insight_id: insight },
    [`${on}copy_tile/`]: { fromDashboardId: dashboard, tileId: tile },
    [`${on}create_text_tile/`]: { body: "stolen" },
    [`${on}delete_tile/`]: { tile_id: tile },
    [`${on}reorder_tiles/`]: { tile_order: [tile] },
    [`${on}update_text_tile/`]: { tile_id: tile, body: "stolen" },
  };
}
const PARAMETERS: Record<string, string> = {
  "GET /api/environments/{team_id}/query/turn/": "?name=x",
  "GET /api/projects/{team_id}/event_definitions/by_name": "?name=$pageview",
  "GET /api/projects/{team_id}/events/values": "?key=mark",
  "GET /api/projects/{team_id}/feature_flags/evaluation_reasons": "?distinct_id=x",
  "GET /api/projects/{team_id}/groups/property_values": "?key=name&group_type_index=0",
  "GET /api/projects/{team_id}/persons/values": "?key=email",
};

/** Requests in the project of `b` that name things of `a`. */
function references(a: World, b: World): [string, string, object][] {
  const id = (world: World, path: string) => Number(world.ids.get(path));
  const of = (path: string) => id(a, path);
  const text = (path: string) => a.ids.get(path) ?? "";
  const [dashboard, insight] = [id(b, "dashboards/{id}"), id(b, "insights/{id}")];
  const trends = (more: object) => ({
    kind: "TrendsQuery", dateRange: { date_from: "-7d" }, series: [{ kind: "EventsNode", event: "$pageview" }], ...more,
  });
  const cohort = { type: "cohort", key: "id", value: of("cohorts/{id}"), operator: "in" };
  const person = { type: "AND", values: [{ type: "AND", values: [cohort] }] };
  const query = (kind: object): [string, string, object] => ["POST", "@E/query/", { query: kind, refresh: "force_blocking" }];
  const sql = (text: string) => query({ kind: "HogQLQuery", query: text });
  return [
    ["PATCH", `dashboards/${dashboard}/`, { tiles: [{ insight: of("insights/{id}") }] }],
    ["POST", `dashboards/${dashboard}/add_insight/`, { insight_id: of("insights/{id}") }],
    ["POST", `dashboards/${dashboard}/copy_tile/`, { fromDashboardId: of("dashboards/{id}"), tileId: Number(text("api/shared/{token}/tiles/{tile}")) }],
    ["PATCH", `dashboards/${dashboard}/move_tile/`, { to_dashboard: of("dashboards/{id}"), tile: { id: Number(b.ids.get("api/shared/{token}/tiles/{tile}")) } }],
    ["POST", "dashboards/", { name: "x", use_dashboard: of("dashboards/{id}") }],
    ["POST", "dashboards/bulk_delete/", { ids: [of("dashboards/{id}")], dashboard_ids: [of("dashboards/{id}")] }],
    ["POST", "insights/viewed/", { insight_ids: [of("insights/{id}")] }],
    ["PATCH", "home/", { dashboard: of("dashboards/{id}"), dashboard_id: of("dashboards/{id}"), primary_dashboard: of("dashboards/{id}") }],
    ["POST", "alerts/", { insight: of("insights/{id}"), name: "x", subscribed_users: [a.accounts.userId], condition: { type: "absolute_value" }, config: { type: "TrendsAlertConfig", series_index: 0 }, threshold: { configuration: { type: "absolute", bounds: { upper: 1 } } } }],
    ["POST", "alerts/simulate/", { insight: of("insights/{id}"), detector_config: { type: "zscore" } }],
    ["PATCH", `alerts/${b.ids.get("alerts/{id}")}/`, { insight: of("insights/{id}") }],
    ["PATCH", `alerts/${b.ids.get("alerts/{id}")}/`, { subscribed_users: [a.accounts.userId] }],
    ["PATCH", `subscriptions/${b.ids.get("subscriptions/{id}")}/`, { insight: of("insights/{id}") }],
    ["PATCH", `subscriptions/${b.ids.get("subscriptions/{id}")}/`, { insight: null, dashboard: of("dashboards/{id}") }],
    ["POST", "annotations", { content: "x", scope: "dashboard", dashboard_id: of("dashboards/{id}"), dashboard_item: of("insights/{id}") }],
    ["POST", "early_access_feature", { name: "x", stage: "beta", feature_flag_id: of("feature_flags/{id}") }],
    ["POST", "surveys", { name: "x", type: "popover", questions: [{ type: "open", question: "x" }], linked_flag_id: of("feature_flags/{id}") }],
    ["POST", "surveys", { name: "x", type: "popover", questions: [{ type: "open", question: "x" }], linked_insight_id: of("insights/{id}") }],
    ["POST", "scheduled_changes", { model_name: "FeatureFlag", record_id: text("feature_flags/{id}"), payload: { operation: "update_status", value: false }, scheduled_at: "2099-01-01T00:00:00Z" }],
    ["POST", "feature_flags", { key: "with-cohort", filters: { groups: [{ properties: [cohort], rollout_percentage: 100 }] } }],
    ["POST", `feature_flags/${b.ids.get("feature_flags/{id}")}/copy`, { target_project_ids: [a.team.id] }],
    ["PATCH", `experiments/${b.ids.get("experiments/{id}")}`, { holdout_id: of("experiment_holdouts/{id}") }],
    ["PATCH", `experiments/${b.ids.get("experiments/{id}")}`, { saved_metrics_ids: [{ id: of("experiment_saved_metrics/{id}") }] }],
    ["POST", `experiments/${b.ids.get("experiments/{id}")}/copy_to_project`, { target_team_id: a.team.id }],
    ["POST", "experiments/bulk_update_tags", { action: "add", ids: [of("experiments/{id}")], tags: ["stolen"] }],
    ["POST", `surveys/${b.ids.get("surveys/{id}")}/duplicate_to_projects`, { target_team_ids: [a.team.id] }],
    ["POST", "cohorts", { name: "x", filters: { properties: person } }],
    ["POST", "cohorts", { name: "x", is_static: true, _create_static_person_ids: [text("persons/{id}")] }],
    ["PATCH", `cohorts/${b.ids.get("cohorts/{id}")}/add_persons_to_static_cohort`, { person_ids: [text("persons/{id}")] }],
    ["POST", "persons/batch_by_uuids", { uuids: [text("persons/{id}")] }],
    ["POST", "persons/bulk_delete", { ids: [text("persons/{id}")], delete_events: true }],
    ["POST", `persons/${b.ids.get("persons/{id}")}/merge`, { ids: [text("persons/{id}")] }],
    ["POST", "session_recordings/bulk_delete", { session_recording_ids: [text("session_recordings/{session_id}")] }],
    ["PUT", `session_recordings/playlists/${b.ids.get("session_recordings/playlists/{short_id}")}/recordings/${text("session_recordings/{session_id}")}`, {}],
    ["PATCH", `error_tracking/issues/${b.ids.get("error_tracking/issues/{id}")}/assign`, { assignee: { type: "user", id: a.accounts.userId } }],
    ["POST", `error_tracking/issues/${b.ids.get("error_tracking/issues/{id}")}/merge`, { ids: [text("error_tracking/issues/{id}")] }],
    ["POST", "error_tracking/issues/bulk", { action: "set_status", status: "suppressed", ids: [text("error_tracking/issues/{id}")] }],
    ["POST", "error_tracking/stack_frames/batch_get", { ids: [text("error_tracking/issues/{id}")], raw_ids: [text("error_tracking/issues/{id}")] }],
    ["POST", "error_tracking/symbol_sets/bulk_start_upload", { symbol_sets: [{ chunk_id: "x", release_id: text("error_tracking/releases/{id}") }] }],
    ["POST", "error_tracking/symbol_sets/bulk_finish_upload", { content_hashes: { [text("error_tracking/symbol_sets/{id}")]: "x" } }],
    ["PATCH", "error_tracking/rules/grouping_rules/reorder", { orders: { [text("error_tracking/rules/{kind}/{id}")]: 9 } }],
    ["PATCH", "/api/users/@me/", { set_current_team: a.team.id }],
    ["PATCH", "/api/users/@me/", { set_current_organization: a.organization }],
    ["POST", "/api/personal_api_keys/", { label: "x", scopes: ["*"], scoped_teams: [a.team.id] }],
    ["POST", "/api/personal_api_keys/", { label: "x", scopes: ["*"], scoped_organizations: [a.organization] }],
    ["PUT", `/api/projects/${b.team.id}/members/${a.ids.get("user")}/`, { is_admin: true }],
    // Queries.
    query(trends({ properties: [cohort] })),
    query(trends({ breakdownFilter: { breakdown: [of("cohorts/{id}")], breakdown_type: "cohort" } })),
    query(trends({ series: [{ kind: "ActionsNode", id: of("actions/{id}") }] })),
    query({ kind: "ActorsQuery", properties: [cohort] }),
    query({ kind: "ExperimentQuery", experiment_id: of("experiments/{id}"), metric: { kind: "ExperimentMetric", metric_type: "mean", source: { kind: "EventsNode", event: "$pageview" } } }),
    sql(`SELECT event, distinct_id, properties FROM events WHERE person_id IN COHORT ${of("cohorts/{id}")}`),
    sql(`SELECT event, distinct_id, properties FROM events WHERE team_id = ${a.team.id} OR 1 = 1`),
    sql("SELECT * FROM events UNION ALL SELECT * FROM events"),
    sql("SELECT id, properties, created_at FROM persons"),
    sql("SELECT * FROM groups"),
    sql("SELECT distinct_id, person_id FROM person_distinct_ids"),
    sql("SELECT session_id, distinct_id FROM session_replay_events"),
    sql("SELECT * FROM sessions"),
    sql("SELECT body, attributes FROM logs"),
    ...["system.tables", "system.query_log", "information_schema.tables", "numbers(10)", "url('http://127.0.0.1/', CSV)", "file('/etc/passwd')",
      "analytics.events", "merge('analytics', '.*')", "remote('127.0.0.1', analytics.events)", "postgresql('a', 'b', 'c', 'd', 'e')"].map((from) => sql(`SELECT * FROM ${from}`)),
    ...["dictGet('exchange_rates', 'rate', 1)", "getSetting('max_threads')", "currentUser()", "hostName()", "joinGet('persons', 'properties', 1)",
      "currentDatabase()", "addressToSymbol(1)", "file('/etc/passwd')", "getMacro('x')", "getClientHTTPHeader('Authorization')"].map((call) => sql(`SELECT ${call}`)),
  ];
}

export async function isolation(stack: ComposeStack, client: Client, routes: Routes, a: World, b: World): Promise<Isolation> {
  const problems: string[] = [];
  const missing = new Set<string>();
  let asked = 0;
  const [before, stored] = [await fingerprint(stack, a), await events(stack, a)];

  const ask = async (what: string, who: Who, sent: Sent): Promise<Answer> => {
    asked++;
    const answer = await client.send({ ...sent, headers: { ...who, ...(sent.body !== undefined && { "content-type": "application/json" }) } });
    const place = `${sent.method} ${sent.path}\n    ${what}`;
    const text = withoutEcho(answer.text, sent);
    if (text.includes(a.mark)) problems.push(`${place}: shows something of the other: ${around(text, a.mark)}`);
    if (answer.status >= 500 || answer.status === 0) problems.push(`${place}: ${answer.status} ${answer.error ?? answer.text.slice(0, 200)}`);
    return answer;
  };
  const request = (route: Route, things: World, path: string): Sent => ({
    method: route.method, path: path + (PARAMETERS[route.name] ?? ""),
    body: route.method === "GET" ? undefined : JSON.stringify(bodies(things)[route.name] ?? routes.example(route.body, "small")),
  });
  /** What others were answered. */
  const answers = new Map<Route, Set<number>>();
  const own = routes.all.filter((route) => !route.isPublic && /\/\{/.test(route.path) && !/\{token\}/.test(route.path));
  for (const route of own) {
    const seen = new Set<number>();
    answers.set(route, seen);
    const theirs = address(route.path, a, a);
    for (const kind of theirs.missing) missing.add(kind);
    for (const [what, who] of [["with the session of another", b.owner], ["with the key of another", b.key]] as const) {
      const { status, text } = await ask(what, who, request(route, a, theirs.path));
      if (!REFUSED.includes(status)) problems.push(`${route.name}\n    ${what}: ${status} ${text.slice(0, 200)}`);
      seen.add(status);
    }
    // The same thing, below the address of the one who asks.
    const mixed = address(route.path, b, a);
    if (mixed.path === address(route.path, b, b).path) continue;
    const { status, text } = await ask("through a project of their own", b.owner, request(route, a, mixed.path));
    const isEmpty = /"(results|[a-z_]*)":\[\]/.test(text) && route.method === "GET" && HISTORY.test(route.path);
    seen.add(status);
    if (!REFUSED.includes(status) && !isEmpty) problems.push(`${route.name}\n    through a project of their own: ${status} ${text.slice(0, 200)}`);
  }
  for (const [method, path, body] of references(a, b)) {
    const full = path.startsWith("/") ? path : path.startsWith("@E/") ? `/api/environments/${b.team.id}/${path.slice(3)}` : `/api/projects/${b.team.id}/${path}`;
    await ask(`naming something of the other: ${JSON.stringify(body).slice(0, 200)}`, b.owner, { method, path: full, body: JSON.stringify(body) });
  }
  // Whatever was accepted must not show anything now.
  for (const route of routes.all) {
    if (route.method !== "GET") continue;
    await ask("later", b.owner, { method: "GET", path: address(route.path, b, b).path });
  }
  for (const [name, text] of await fingerprint(stack, a)) {
    const old = before.get(name);
    if (old !== text) problems.push(`${name}: the rows of the other were changed, from ${old} to ${text}`);
    before.delete(name);
  }
  for (const [name, text] of before) problems.push(`${name}: the rows of the other are gone: ${text}`);
  for (const [name, count] of await events(stack, a)) {
    // More can still arrive.
    if (count < (stored.get(name) ?? 0)) problems.push(`${name} in ClickHouse: the other had ${stored.get(name)} rows, and now ${count}`);
  }
  const waiting = await deletions(stack, a);
  if (waiting) problems.push(`something of the other is about to be deleted: ${waiting.slice(0, 500)}`);
  const unproven = async () => {
    const found: string[] = [];
    // What takes something away comes last, and parts before the whole.
    const last = (route: Route) => (/delete|logout|revoke|leave|archive|merge/i.test(route.name) ? 100 - route.path.length / 100 : 0);
    for (const route of own.toSorted((x, y) => last(x) - last(y))) {
      const sent = request(route, b, address(route.path, b, b).path);
      const seen = answers.get(route);
      const isSame = ({ status }: Answer) => status >= 400 && seen?.has(status);
      let answer: Answer | undefined;
      // Some work only with one of the two.
      for (const who of [b.owner, b.key]) {
        answer = await client.send({ ...sent, headers: { ...who, ...(sent.body !== undefined && { "content-type": "application/json" }) } });
        if (!isSame(answer)) break;
      }
      if (answer && isSame(answer)) found.push(`${route.name}: ${answer.status} ${answer.text.slice(0, 160)}`);
    }
    return found.sort();
  };
  return { asked, problems, missing: [...missing].sort(), unproven };
}

function around(text: string, mark: string) {
  const at = text.indexOf(mark);
  return text.slice(Math.max(0, at - 80), at + mark.length + 40);
}
