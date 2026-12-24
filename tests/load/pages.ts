// How long the pages with the heaviest queries take in a large project, and how much memory
// ClickHouse needs for them, with the limits of deploy/compose.yml: 2 GB for ClickHouse and
// 2 CPUs and 4 GB for all. `--events 30` (the default) are the millions of events, at 15 million
// a month, of 500,000 persons. In addition there are a million AI events, 300,000 exceptions,
// 10 million logs, 5 million spans and 100,000 recordings. Every page is asked for three times,
// the first time without anything in a cache. `--only ai:,sessions` measures those with one of these in their name.
import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { app, finish, millions as given, only, quick } from "../../tools/test/lib/options.ts";
import { seedAccounts } from "../../tools/test/lib/seed.ts";
import { LANE, results, run, Stack } from "../../tools/test/lib/stack.ts";

const SCALE = quick ? 0.02 : 1;
const EVENTS = quick ? 500_000 : (given || 30) * 1_000_000;
const DAYS = Math.max(30, Math.round(EVENTS / 500_000));
/** The number is in insight_speed.sql too. */
const PERSONS = 500_000;
const AI = 1_000_000 * SCALE;
const ERRORS = 300_000 * SCALE;
const LOGS = 10_000_000 * SCALE;
const SPANS = 5_000_000 * SCALE;
/** Nobody waits longer. */
const MOST_MS = 10_000;
const LIMITS = { cpus: 2, memoryMb: 4096 };

const directory = results("pages");
const problems: string[] = [];
const say = (line: string) => {
  console.log(line);
  // At once, so that a run that is cut off leaves what it has.
  appendFileSync(join(directory, "report.md"), `${line}\n`);
};
const began = Date.now();
const clock = () => `${((Date.now() - began) / 1000).toFixed(0)} s`;

// Filling is faster with more memory. Afterwards ClickHouse gets what it has on a server.
process.env.CLICKHOUSE_MEMORY = "9g";
const stack = await Stack.start({ ...app, diskGb: 40 });

/** The work in parts, some at the same time. */
async function fill(name: string, count: number, size: number, sql: (from: number, count: number) => string, together = 5) {
  let next = 0;
  const one = async () => {
    while (next < count) {
      const from = next;
      next += size;
      const text = `${sql(from, Math.min(size, count - from))} SETTINGS max_block_size = 25000, min_insert_block_size_rows = 25000, max_threads = 2,
        max_memory_usage = 2500000000, max_partitions_per_insert_block = 0, insert_allow_materialized_columns = 1`;
      // Merges need memory too, and more at some times than at others.
      for (let left = 4; ; left--) {
        try {
          await stack.analytics(text);
          break;
        } catch (error) {
          if (left === 0) throw error;
          say(`${name} from ${from} again: ${String(error).slice(0, 200)}`);
          await sleep(10_000);
        }
      }
    }
  };
  await Promise.all(Array.from({ length: together }, one));
  say(`${name}: ${count} after ${clock()}`);
}
/** Text of `words` words, another one for each `seed`. */
const prose = (words: number, seed: string) =>
  `arrayStringConcat(arrayMap(i -> ['the','order','customer','was','shipped','late','and','asks','for','refund','please','check','invoice','number','with','address','in','Berlin','today','because'][1 + cityHash64(${seed}, i) % 20], range(${words})), ' ')`;
const person = (n: string) => `toUUID(concat('00000000-0000-4000-8000-', leftPad(hex(toUInt64(${n})), 12, '0')))`;

try {
  const accounts = await seedAccounts(stack, ["Large"]);
  const [team] = accounts.teams;
  const start = Math.floor(Date.now() / 1000) - DAYS * 86_400;

  await stack.sql(`
    INSERT INTO persons (id, team_id, uuid, properties, is_identified, version, created_at) OVERRIDING SYSTEM VALUE
    SELECT 10000000 + n, ${team.id}, ('00000000-0000-4000-8000-' || lpad(to_hex(n), 12, '0'))::uuid,
      jsonb_build_object('email', 'user-' || n || '@example.com', 'name', substr(md5(n::text), 1, 9),
        'plan', (ARRAY['free', 'free', 'free', 'pro', 'team'])[1 + n % 5], '$browser', 'Chrome', '$os', 'Windows',
        '$initial_current_url', 'https://example.com/product/' || n % 2000, '$initial_referrer', '$direct',
        '$geoip_city_name', 'City ' || n % 300, 'about', repeat(md5(n::text), 8)),
      true, 1700000000000000 + n, now() - (n * 7919::bigint % ${PERSONS}) * interval '10 seconds'
    FROM generate_series(0, ${PERSONS - 1}) AS n;
    INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
    SELECT ${team.id}, 'user-' || n, 10000000 + n, 1700000000000000 + n FROM generate_series(0, ${PERSONS - 1}) AS n;
    SELECT setval(pg_get_serial_sequence('persons', 'id'), ${11_000_000});
    INSERT INTO group_types (project_id, type_index, group_type) VALUES (${team.id}, 0, 'company');
    INSERT INTO groups (team_id, type_index, group_key, properties, version, created_at)
    SELECT ${team.id}, 0, 'org-' || n, jsonb_build_object('name', 'Group ' || n, 'employees', n % 900), 1700000000000000, now() - interval '30 days'
    FROM generate_series(0, 4999) AS n;
    INSERT INTO error_issues (id, team_id, name, description, first_seen)
    SELECT md5('issue ' || n)::uuid, ${team.id}, 'TypeError ' || n, 'Cannot read properties of undefined (reading ''' || n || ''')', now() - n * interval '1 hour'
    FROM generate_series(0, 1999) AS n;`);
  await stack.sql("VACUUM ANALYZE persons, person_distinct_ids, groups, error_issues;");
  const copied = (table: string, columns: string) => stack.analytics(`INSERT INTO ${table} (${columns}, is_deleted)
    SELECT ${columns.replace("team_id, id", "team_id, uuid")}, 0 FROM postgresql('{postgres}', 'analytics', '${table}', 'analytics', 'dev')`);
  await copied("persons", "team_id, id, properties, is_identified, created_at, version");
  await copied("groups", "team_id, type_index, group_key, properties, created_at, version");
  say(`persons and groups after ${clock()}`);

  // The events of tools/test/insight-speed.
  const events = readFileSync(new URL("../../crates/query/tests/insight_speed.sql", import.meta.url), "utf8").split("\nSETTINGS ")[0];
  await fill("events", EVENTS, 500_000, (from, count) => {
    const values: Record<string, number> = { team: team.id, from, count, total: EVENTS, start, seconds: DAYS * 86_400 };
    return events.replaceAll(/\{(\w+):\w+\}/g, (_, name) => String(values[name]));
  });

  // Traces of eight events, a third of which asks for a tool. What was said is about 3 KB.
  await fill("AI events", AI, 50_000, (from, count) => `
    INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties, elements_chain,
      person_id, person_created_at, person_properties, person_mode, session_id, historical_migration, version)
    WITH intDiv(number, 8) AS trace, number % 8 AS place, cityHash64(number, 11) AS h, cityHash64(trace, 12) AS ht, ht % 20000 AS n,
      now64(6) - toIntervalSecond(ht % 2592000) + toIntervalSecond(place) AS at,
      multiIf(place = 0, '$ai_trace', place IN (3, 6), '$ai_span', '$ai_generation') AS name
    SELECT ${team.id}, generateUUIDv4(number), name, concat('user-', toString(n)), at, at,
      concat('{"$ai_trace_id":"trace-', toString(trace), '","$ai_session_id":"chat-', toString(intDiv(trace, 4)), '","$ai_span_id":"', hex(h), '"',
        if(place = 0, '', concat(',"$ai_parent_id":"trace-', toString(trace), '"')), ',"$ai_span_name":"', ['answer','search','plan','sum up'][1 + h % 4],
        '","$ai_latency":', toString(h % 9000 / 1000), ',"$browser":"', ['Chrome','Safari'][1 + ht % 2], '"',
        if(name != '$ai_generation', '', concat(',"$ai_model":"', ['large-1','small-2','tiny-3'][1 + h % 3], '","$ai_provider":"example","$ai_input_tokens":', toString(h % 4000),
          ',"$ai_output_tokens":', toString(h % 900), ',"$ai_total_cost_usd":', toString(h % 1000 / 100000), if(h % 3 = 0, concat(',"$ai_tools_called":"tool_', toString(h % 20), '"'), ''),
          if(h % 25 = 0, concat(',"$ai_is_error":true,"$ai_error":"Rate limit ', toString(h % 60), '"'), ''))),
        ',"$ai_input":[{"role":"user","content":"', ${prose(360, "h")}, '"}],"$ai_output_choices":[{"role":"assistant","content":"', ${prose(140, "h + 1")}, if(h % 500 = 7, ' Zebra', ''), '"}]}'),
      '', ${person("n")}, now64(3) - INTERVAL 60 DAY, '{"plan":"free"}', 'full', '', false, 1
    FROM numbers(${from}, ${count})`);

  await fill("exceptions", ERRORS, 50_000, (from, count) => `
    INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties, elements_chain,
      person_id, person_created_at, person_properties, person_mode, session_id, historical_migration, version)
    WITH cityHash64(number, 21) AS h, toUInt64(2000 * pow((h % 10007) / 10007, 3)) AS issue, h % 60000 AS n,
      now64(6) - toIntervalSecond(cityHash64(number, 22) % 2592000) AS at
    SELECT ${team.id}, generateUUIDv4(number), '$exception', concat('user-', toString(n)), at, at,
      concat('{"$exception_issue_id":"', replaceRegexpOne(lower(hex(MD5(concat('issue ', toString(issue))))), '^(.{8})(.{4})(.{4})(.{4})(.{12})$', '\\\\1-\\\\2-\\\\3-\\\\4-\\\\5'),
        '","$exception_fingerprint":"f', toString(issue), '","$exception_types":["TypeError"],"$exception_values":["Cannot read ', toString(issue), '"],"$exception_sources":["app.js"],"$exception_functions":["run"],"$lib":"web","$browser":"',
        ['Chrome','Safari'][1 + h % 2], '","$os":"Windows","$exception_list":[{"type":"TypeError","value":"', ${prose(200, "issue")}, '"}]}'),
      '', ${person("n")}, now64(3) - INTERVAL 60 DAY, '{"plan":"free"}', 'full',
      concat('0197c5a0-0000-7000-8000-', leftPad(toString(n), 12, '0')), false, 1
    FROM numbers(${from}, ${count})`);

  const service = "['web','api','worker','billing','mail','search','auth','images','cron','gateway','reports','export'][1 + toUInt64(12 * pow((h % 997) / 997, 2))]";
  const HOST = "map('host.name', concat('node-', toString(h % 40)), 'deployment.environment', ['production','staging'][1 + (h % 10 = 0)])";
  await fill("logs", LOGS, 250_000, (from, count) => `
    INSERT INTO logs (team_id, uuid, timestamp, observed_timestamp, trace_id, span_id, trace_flags, body, severity_text, severity_number,
      service_name, attributes, resource_attributes, resource_fingerprint, instrumentation_scope, event_name, bytes, expires_at)
    WITH cityHash64(number, 31) AS h, now64(6) - toIntervalMicrosecond(intDiv(number * 1209600000000, ${LOGS})) AS at,
      multiIf(h % 50 = 0, 'error', h % 12 = 1, 'warn', h % 5 = 2, 'debug', 'info') AS level
    SELECT ${team.id}, generateUUIDv4(number), at, at, hex(MD5(toString(intDiv(number, 8)))), substring(hex(MD5(toString(number))), 1, 16), 0,
      concat(['Request finished','Payment refused for order','Cache miss of key','Job started','Sent mail to user'][1 + h % 5], ' ', toString(h % 1000000), ' in ', toString(h % 900), ' ms ', ${prose(12, "h % 5000")}),
      level, multiIf(level = 'error', 17, level = 'warn', 13, level = 'debug', 5, 9), ${service},
      map('http.route', concat('/v1/', toString(h % 60)), 'http.status_code', toString([200, 200, 204, 404, 500][1 + h % 5]), 'user.id', toString(h % 90000)),
      ${HOST}, h % 480, 'app', '', 300, now() + INTERVAL 30 DAY
    FROM numbers(${from}, ${count})`);
  await fill("spans", SPANS, 250_000, (from, count) => `
    INSERT INTO trace_spans (team_id, uuid, trace_id, span_id, parent_span_id, is_root_span, trace_state, name, kind, flags, timestamp, end_time, duration_nano,
      observed_timestamp, service_name, attributes, resource_attributes, resource_fingerprint, instrumentation_scope, status_code, status_message, events, links, bytes, expires_at)
    WITH cityHash64(number, 41) AS h, intDiv(number, 10) AS trace, number % 10 AS place, h % 400000000 AS took,
      now64(6) - toIntervalMicrosecond(intDiv(trace * 6048000000000, ${SPANS})) + toIntervalMillisecond(place) AS at
    SELECT ${team.id}, generateUUIDv4(number), hex(MD5(toString(trace))), substring(hex(MD5(toString(number))), 1, 16),
      if(place = 0, '', substring(hex(MD5(toString(trace * 10 + intDiv(place - 1, 2)))), 1, 16)), place = 0, '',
      if(place = 0, concat('GET /v1/', toString(cityHash64(trace) % 20)), concat(['query','cache','render'][1 + h % 3], ' ', toString(h % 30))), if(place = 0, 2, 1), 0,
      at, at + toIntervalMicrosecond(intDiv(took, 1000)), took, at, if(place = 0, 'gateway', ${service}),
      map('db.system', ['postgres','redis','none'][1 + h % 3], 'http.route', concat('/v1/', toString(h % 60))), ${HOST}, h % 480, 'app',
      if(h % 40 = 0, 2, 0), '', '[]', '[]', 400, now() + INTERVAL 30 DAY
    FROM numbers(${from}, ${count})`);
  // About 100,000 sessions of the last month were recorded, in four parts.
  await stack.analytics(`
    INSERT INTO replay_blocks (team_id, session_id, block_id, window_id, distinct_id, first_timestamp, last_timestamp, location, offset, length, event_count, click_count,
      keypress_count, mouse_activity_count, console_log_count, console_warn_count, console_error_count, active_milliseconds, first_url, snapshot_source, expires_at, version, is_deleted)
    SELECT team_id, session_id, generateUUIDv4(rowNumberInAllBlocks()), 'w', distinct_id, timestamp - toIntervalMinute(part), timestamp - toIntervalMinute(part) + toIntervalSecond(50),
      'replay/none', 0, 1000, 200, part, 3, 50, 2, 1, part % 2, 20000, 'https://example.com/pricing', 'web', now() + INTERVAL 30 DAY, 1, 0
    FROM (SELECT team_id, session_id, distinct_id, timestamp FROM events WHERE team_id = ${team.id} AND event = '$pageleave' AND timestamp > now() - INTERVAL 30 DAY
      AND cityHash64(session_id) % 12 = 0) ARRAY JOIN range(4) AS part SETTINGS max_memory_usage = 2500000000`);
  say(`recordings: ${(await stack.analytics("SELECT uniq(session_id) FROM replay_blocks")).trim()} after ${clock()}`);

  // From here on like the server that it is for, with empty caches.
  await run("docker", ["update", "--memory", "2g", "--memory-swap", "2g", `${LANE}-test-clickhouse`]);
  await stack.limit(LIMITS);
  for (const service of ["app", "postgres", "clickhouse"] as const) await stack.kill(service);
  for (const service of ["postgres", "clickhouse", "app"] as const) {
    await stack.startService(service);
    await stack.ready(service, 300);
  }
  say(`ready after ${clock()}. ${(await stack.analytics(`SELECT concat(table, ' ', toString(sum(rows)), ' rows, ', formatReadableSize(sum(bytes_on_disk)), ', ', toString(count()), ' parts') FROM system.parts
    WHERE active AND table IN ('events', 'sessions', 'logs', 'trace_spans', 'replay_blocks', 'persons') GROUP BY table ORDER BY table`)).trim().replaceAll("\n", "; ")}`);
  say(`the table of sessions is used: ${(await stack.analytics("SELECT countIf(has_counts) FROM sessions_ready")).trim() !== "0"}`);

  const headers = { authorization: `Bearer ${accounts.apiKey}`, "content-type": "application/json" };
  const base = `${stack.directUrl}/api/projects/${team.id}`;
  type Answer = { status: number; body: any };
  const call = async (method: string, path: string, body?: unknown): Promise<Answer> => {
    const response = await fetch(path.startsWith("http") ? path : `${base}${path}`, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(120_000),
    });
    const text = await response.text();
    let answer: unknown = text;
    try { answer = JSON.parse(text); } catch {}
    return { status: response.status, body: answer };
  };
  const query = (node: object) => call("POST", `${stack.directUrl}/api/environments/${team.id}/query/`, { query: node, refresh: "force_blocking" });
  const sql = (text: string, more: object = {}) => query({ kind: "HogQLQuery", query: text, ...more });

  say("\n| | first ms | again, ms | most memory of one query, MB | rows read, millions | |\n|---|---|---|---|---|---|");
  /** `check` says what is wrong with an answer, also with one that is empty. `atOnce` queries that a
   * page sends together wait for each other: two run at a time. */
  const measure = async (name: string, ask: () => Promise<Answer>, check?: (body: any) => string | undefined, atOnce = 1) => {
    if (only && !only.split(",").some((part) => name.includes(part))) return;
    const from = (await stack.analytics("SELECT toString(now64(6))")).trim();
    const taken: number[] = [];
    let note = "";
    for (let round = 0; round < 3; round++) {
      const at = performance.now();
      try {
        const answer = await ask();
        const wrong = answer.status >= 300 ? `status ${answer.status} ${JSON.stringify(answer.body).slice(0, 220)}` : check?.(answer.body);
        if (wrong) note ||= wrong;
      } catch (error) {
        note ||= String(error);
      }
      taken.push(performance.now() - at);
    }
    await stack.analytics("SYSTEM FLUSH LOGS query_log");
    const [memory, rows, failed] = (await stack.analytics(`SELECT intDiv(max(memory_usage), 1000000), round(max(read_rows) / 1000000, 1), countIf(exception_code != 0) FROM system.query_log
      WHERE event_time_microseconds >= '${from}' AND type != 'QueryStart' AND query_kind = 'Select' AND query NOT LIKE '%system.%' AND interface = 2`)).trim().split("\t");
    const most = Math.max(...taken);
    if (failed !== "0") note += ` ${failed} queries failed in ClickHouse`;
    if (note) problems.push(`${name}: ${note}`);
    if (most > MOST_MS * Math.ceil(atOnce / 2)) problems.push(`${name} took ${most.toFixed(0)} ms`);
    say(`| ${name} | ${taken[0].toFixed(0)} | ${Math.max(...taken.slice(1)).toFixed(0)} | ${memory} | ${rows} | ${note} |`);
  };
  const rows = (body: any) => (body.results?.length > 0 ? undefined : `no rows: ${JSON.stringify(body).slice(0, 150)}`);
  const encoded = (value: unknown) => encodeURIComponent(JSON.stringify(value));

  // As web/src/features/events/sessions.ts asks for them.
  const OWN = ["session_id", "distinct_id", "$start_timestamp", "$end_timestamp"];
  const SHOWN = [...OWN, "$session_duration", "$entry_current_url", "$pageview_count", "$is_bounce"];
  const sessions = (more: object, select: string[] = [...OWN, ...SHOWN]) => () =>
    query({ kind: "SessionsQuery", select, properties: [], orderBy: ["$end_timestamp DESC"], limit: 100, offset: 0, ...more });
  const plan = { type: "person", key: "plan", value: ["pro"], operator: "exact" };
  const browser = { type: "event", key: "$browser", value: ["Chrome"], operator: "exact" };
  await measure("sessions: last hour", sessions({ after: "-1h" }), rows);
  for (const after of ["-7d", "-30d", "all"]) {
    await measure(`sessions: ${after}`, sessions({ after }), rows);
    await measure(`sessions: ${after}, by duration`, sessions({ after, orderBy: ["$session_duration DESC"] }), rows);
    await measure(`sessions: ${after}, with an event`, sessions({ after, event: "purchase" }), rows);
    await measure(`sessions: ${after}, with two filters`, sessions({ after, properties: [browser, plan] }), rows);
    await measure(`sessions: ${after}, by views`, sessions({ after, orderBy: ["$pageview_count DESC"] }), rows);
    await measure(`sessions: ${after}, with many views`, sessions({ after, properties: [{ type: "session", key: "$pageview_count", value: 6, operator: "gt" }] }), rows);
    await measure(`sessions: ${after}, counted by page`, sessions({ after, orderBy: ["count() DESC"] }, ["$entry_pathname", "count()"]), rows);
  }
  await measure("sessions: page 20 of a week", sessions({ after: "-7d", offset: 2000 }), rows);

  // As persons-table.tsx and group-page.tsx.
  const persons = await call("GET", "/persons/?limit=100");
  const ids = persons.body.results.map(({ uuid }: { uuid: string }) => uuid);
  await measure("last seen: 100 persons", () => sql("SELECT toString(person_id) AS person, max(timestamp) FROM events WHERE person_id IN {ids} AND timestamp > now() - INTERVAL 90 DAY GROUP BY person LIMIT 100", { values: { ids } }), rows);
  await measure("last seen: people of a group", () => sql("SELECT toString(person_id) AS person, argMax(distinct_id, timestamp) AS id, max(timestamp) AS last FROM events WHERE $group_0 = 'org-77' AND timestamp > now() - INTERVAL 90 DAY GROUP BY person ORDER BY last DESC LIMIT 500"), rows);
  await measure("last seen: groups of a person", () => sql(`SELECT $group_0, $group_1, $group_2, $group_3, $group_4, max(timestamp) AS last FROM events WHERE person_id = '${ids[3]}' AND timestamp > now() - INTERVAL 90 DAY GROUP BY $group_0, $group_1, $group_2, $group_3, $group_4 ORDER BY last DESC LIMIT 500`));
  await measure("last seen: groups of a person, endpoint", () => call("GET", `/persons/${ids[3]}/groups/`));
  await measure("last seen: definitions of events", () => call("GET", "/event_definitions/?ordering=-last_seen_at"));
  for (const order of ["properties.email", "person_display_name DESC", "created_at", "is_identified"]) {
    await measure(`persons: by ${order}`, () => call("GET", `/persons/?order_by=${encodeURIComponent(order)}`), rows);
  }
  await measure("persons: filter and order", () => call("GET", `/persons/?order_by=properties.email&properties=${encoded([plan])}`), rows);
  await measure("groups: by employees", () => call("GET", "/groups/?group_type_index=0&order_by=properties.employees%20DESC"), rows);

  const explorer = (more: object) => () => query({ kind: "EventsQuery", select: ["*", "event", "person", "coalesce(properties.$current_url, properties.$screen_name)", "properties.$lib", "timestamp"],
    orderBy: ["timestamp DESC"], after: "-7d", limit: 100, ...more });
  await measure("events: newest", explorer({}), rows);
  await measure("events: rare, 30 days", explorer({ after: "-30d", event: "purchase", properties: [plan] }), rows);
  await measure("events: by a property, 7 days", explorer({ orderBy: ["properties.price DESC"], event: "purchase" }), rows);
  await measure("events: counted by page, 30 days", () => query({ kind: "EventsQuery", select: ["properties.$pathname", "count()"], orderBy: ["count() DESC"], after: "-30d", limit: 100 }), rows);

  const isError = encoded([{ type: "event", key: "$ai_is_error", value: ["true"], operator: "exact" }]);
  const FILTERS: [string, string][] = [
    ["", ""], ["person", `&properties=${encoded([plan])}`], ["event", `&properties=${isError}`],
    ["person and event", `&properties=${encoded([plan, browser])}`], ["a word of the prompt", `&properties=${encoded([{ type: "event", key: "$ai_input", value: "Berlin", operator: "icontains" }])}`],
    ["a rare word of the answer", `&properties=${encoded([{ type: "event", key: "$ai_output_choices", value: "zebra", operator: "icontains" }])}`],
    ["a tool", "&tool=tool_3"], ["an error", "&error=Rate%20limit%2025"], ["only errors", "&errors=true"], ["search", "&search=trace-77"], ["a model", "&model=tiny-3"],
  ];
  for (const days of [7, 30]) {
    for (const [name, filter] of FILTERS) {
      await measure(`ai: traces, ${days} days${name && `, ${name}`}`, () => call("GET", `/ai/traces/?date_from=-${days}d${filter}`), name === "" ? rows : undefined);
    }
    for (const list of ["overview", "events", "sessions", "users", "errors", "tools"]) {
      await measure(`ai: ${list}, ${days} days`, () => call("GET", `/ai/${list}/?date_from=-${days}d`));
      await measure(`ai: ${list}, ${days} days, person`, () => call("GET", `/ai/${list}/?date_from=-${days}d&properties=${encoded([plan])}`));
    }
  }
  await measure("ai: one trace", () => call("GET", "/ai/traces/trace-77/"));

  await measure("digest: a week", () => call("GET", "/web_analytics/weekly_digest/"), (body) => (body.metadata?.data_status === "ok" ? undefined : "no data"));
  await measure("digest: 30 days", () => call("GET", "/web_analytics/weekly_digest/?days=30"), (body) => (body.metadata?.data_status === "ok" ? undefined : "no data"), 4);
  await measure("digest: the mail", () => sql(`SELECT uniqIf(person_id, timestamp > now() - INTERVAL 7 DAY), countIf(timestamp > now() - INTERVAL 7 DAY),
    uniqIf(person_id, timestamp <= now() - INTERVAL 7 DAY), countIf(timestamp <= now() - INTERVAL 7 DAY) FROM events WHERE event = '$pageview' AND timestamp > now() - INTERVAL 14 DAY`), rows);

  const web = (days: number, kind: string, more: object = {}) => ({ kind, dateRange: { date_from: `-${days}d` }, properties: [], doPathCleaning: true, filterTestAccounts: false, compareFilter: { compare: true }, ...more });
  const table = (days: number, breakdownBy: string, more: object = {}) => web(days, "WebStatsTableQuery", { breakdownBy, limit: 10, ...more });
  for (const days of [7, 30]) {
    const views = { kind: "TrendsQuery", dateRange: { date_from: `-${days}d` }, interval: "day", compareFilter: { compare: true }, series: [{ kind: "EventsNode", event: "$pageview", math: "dau" }] };
    const overview: [string, object][] = [
      ["numbers", web(days, "WebOverviewQuery")], ["chart", views],
      ["pages", table(days, "Page", { includeBounceRate: true, includeAvgTimeOnPage: true })],
      ["channels", table(days, "InitialChannelType", { includeBounceRate: true })],
      ["devices", table(days, "DeviceType")], ["map", table(days, "Country", { limit: 300 })],
    ];
    for (const [name, node] of [...overview,
      ["entry pages", table(days, "InitialPage", { includeBounceRate: true })], ["exit pages", table(days, "ExitPage")],
      ["referrers", table(days, "InitialReferringDomain", { includeBounceRate: true })],
      ["numbers of a country", web(days, "WebOverviewQuery", { properties: [{ key: "$geoip_country_code", type: "event", operator: "exact", value: ["DE"] }] })],
      ["numbers with a goal", web(days, "WebOverviewQuery", { conversionGoal: { customEventName: "purchase" } })],
      ["attribution", { kind: "SessionAttributionExplorerQuery", groupBy: ["ChannelType"], limit: 200, filters: { dateRange: { date_from: `-${days}d` }, properties: [] } }],
    ] as [string, object][]) await measure(`web: ${name}, ${days} days`, () => query(node), rows);
    await measure(`web: all of the overview at once, ${days} days`, async () => {
      const answers = await Promise.all(overview.map(([, node]) => query(node)));
      return answers.find(({ status }) => status >= 300) ?? answers[0];
    }, rows, overview.length);
  }

  const scope = { filters: [], filter_test_accounts: false };
  for (const from of ["-7d", "-30d"]) {
    for (const order_by of ["last_seen", "users"]) {
      await measure(`errors: list, ${from}, by ${order_by}`, () => call("POST", "/error_tracking/issues/query", { ...scope, date_range: { date_from: from }, order_by }), rows);
    }
    await measure(`errors: list, ${from}, of persons`, () => call("POST", "/error_tracking/issues/query", { ...scope, date_range: { date_from: from }, filters: [plan] }), rows);
  }
  const listed = await call("POST", "/error_tracking/issues/query", { ...scope, date_range: { date_from: "-30d" }, order_by: "occurrences" });
  const issue = listed.body.results?.[0]?.id;
  for (const part of ["numbers", "events"]) {
    await measure(`errors: ${part} of an issue`, () => call("POST", `/error_tracking/issues/${issue}/${part}`, { ...scope, date_range: { date_from: "-30d" }, search: "" }));
  }

  for (const from of ["-24h", "-7d"]) {
    const asked = { dateRange: { date_from: from } };
    const logs = (path: string, more: object = {}, check?: (body: any) => string | undefined, group = "logs") =>
      measure(`${group}: ${path}, ${from}`, () => call("POST", `/${group === "logs" ? "logs" : "tracing/spans"}/${path}/`, { query: { ...asked, ...more } }), check);
    await logs("query", {}, rows);
    await measure(`logs: search, ${from}`, () => call("POST", "/logs/query/", { query: { ...asked, searchTerm: "refused for order 77" } }));
    await logs("sparkline");
    await logs("services", { compareFilter: { compare: true } });
    await logs("patterns");
    await logs("patterns_diff");
    await logs("group_by", { groupBys: [{ type: "log_attribute", key: "http.route" }, { type: "log", key: "service_name" }] });
    await logs("facet_values", { facetField: "service_name" });
    await logs("query", {}, rows, "spans");
    await logs("sparkline", {}, undefined, "spans");
    await logs("operations", {}, undefined, "spans");
    await logs("aggregate", {}, undefined, "spans");
    await logs("latency-heatmap", {}, undefined, "spans");
    await logs("service_health", { spanScope: "all" }, undefined, "spans");
    await logs("attribute-breakdown", { breakdownKey: "db.system", breakdownType: "span_attribute" }, undefined, "spans");
    await logs("tree", { spanName: "GET /v1/3", serviceName: "gateway" }, undefined, "spans");
  }
  await measure("logs: anomalies, 24 hours", () => call("POST", "/logs/anomalies/scan/", { serviceName: "web", dateRange: { date_from: "-24h" } }));

  for (const from of ["-3d", "-30d"]) {
    await measure(`recordings: ${from}`, () => call("GET", `/session_recordings?date_from=${from}`), rows);
    await measure(`recordings: ${from}, of persons`, () => call("GET", `/session_recordings?date_from=${from}&properties=${encoded([plan])}`), rows);
    await measure(`recordings: ${from}, with an event`, () => call("GET", `/session_recordings?date_from=${from}&events=${encoded(["purchase"])}`), rows);
    await measure(`recordings: ${from}, by activity`, () => call("GET", `/session_recordings?date_from=${from}&order=activity_score`));
  }
  await measure("flags: whom a condition reaches", () => call("POST", "/feature_flags/user_blast_radius/", { condition: { properties: [plan], rollout_percentage: 100 } }));
  await measure("values of an event property", () => call("GET", "/events/values/?key=%24pathname"));
  await measure("values of a person property", () => call("GET", "/persons/values/?key=email&value=77"));
  const kills = stack.outOfMemoryKills();
  if (kills) problems.push(`${kills} processes were killed for lack of memory`);
} catch (error) {
  // Why a service ended is gone with its container.
  console.log(await stack.state());
  throw error;
} finally {
  await Stack.clean();
}
finish("pages", problems, directory);
