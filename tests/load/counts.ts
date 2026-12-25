// The update to v0.2.2 on a large project: how long migration 0015 takes, how long the job that
// gives all sessions their counts, how much memory, whether events keep coming in, and how fast
// lists of sessions are before, during and after. Then every count is compared with the events.
//
//   node tests/load/counts.ts --from OLD_BINARY --to NEW_BINARY [--events 12]
//   node tests/load/counts.ts --to NEW_BINARY --crash [--events 3]
//
// `--crash` stops the server at bad moments of the migration and of the job instead, and deletes
// and merges persons right afterwards. Nothing here merges a table by hand: the job has to.
import { randomBytes, randomUUID } from "node:crypto";
import { copyFileSync, mkdirSync, readFileSync, renameSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { parseArgs } from "node:util";
import { seedAccounts } from "../../tools/test/lib/seed.ts";
import { LANE, LANE_DIR, run, Stack, until } from "../../tools/test/lib/stack.ts";

const { values } = parseArgs({
  options: { from: { type: "string" }, to: { type: "string" }, events: { type: "string" }, crash: { type: "boolean", default: false }, only: { type: "string" } },
});
const { from, to, crash } = values;
if (!to || (!from && !crash)) throw new Error("Give --from and --to, or --crash and --to.");
const EVENTS = Number(values.events ?? (crash ? 3 : 12)) * 1_000_000;
const DAYS = 60;
const PERSONS = 500_000;

type Json = Record<string, any>;
const began = Date.now();
const problems: string[] = [];
const say = (text: string) => console.log(`${((Date.now() - began) / 1000).toFixed(0).padStart(5)} s  ${text}`);
const problem = (text: string) => { problems.push(text); say(`PROBLEM ${text}`); };
const seconds = (since: number) => ((Date.now() - since) / 1000).toFixed(1);

mkdirSync(join(LANE_DIR, "counts"), { recursive: true });
const binary = join(LANE_DIR, "counts", "analytics");
const install = (path: string) => { copyFileSync(path, `${binary}.new`); renameSync(`${binary}.new`, binary); };

install(from ?? to);
process.env.CLICKHOUSE_MEMORY = crash ? "4g" : "6g";
const stack = await Stack.start({ binary, diskGb: 40 });
const ask = async (text: string) => (await stack.analytics(text)).trim();
const person = (n: number) => `00000000-0000-4000-8000-${n.toString(16).padStart(12, "0")}`;

/** What takes the memory of ClickHouse at its worst, in MB, since the last call. */
let peak = 0;
const watching = setInterval(() => { peak = Math.max(peak, stack.usage("clickhouse").anonymousMb); }, 500);
const worst = () => { const was = peak; peak = 0; return was.toFixed(0); };
/** The longest and largest of some queries since a time. */
const queries = async (since: string, like: string) => {
  await ask("SYSTEM FLUSH LOGS query_log");
  return ask(`SELECT concat(toString(count()), ' queries, median ', toString(round(quantile(0.5)(query_duration_ms))), ' ms, longest ', toString(max(query_duration_ms)),
    ' ms, most memory ', toString(intDiv(max(memory_usage), 1000000)), ' MB, failed ', toString(countIf(exception_code != 0)))
    FROM system.query_log WHERE type != 'QueryStart' AND event_time_microseconds >= '${since}' AND query LIKE '${like}'`);
};
const now = () => ask("SELECT toString(now64(6))");

/** Events that come in the whole time, some of them twice, some for old sessions. */
class Load {
  readonly sent = new Set<string>();
  private ends = false;
  private work: Promise<void>[] = [];
  mostWaiting = 0;
  slowest = 0;
  refused = 0;
  /** `old`: sessions that are there already, whose events must not disturb a comparison of lists. */
  private readonly token: string;
  private readonly old: string[];
  private readonly perSecond = 300;
  constructor(token: string, old: string[]) { this.token = token; this.old = old; }
  start() { this.work = [this.send(), this.look()]; }
  private async send() {
    let session = "", again: Json[] = [];
    for (let n = 0; !this.ends; n++) {
      if (n % 3 === 0) session = this.old.length && n % 2 ? this.old[n % this.old.length]! : v7();
      const batch: Json[] = Array.from({ length: this.perSecond / 2 }, (_, at) => ({
        uuid: randomUUID(), event: ["$pageview", "$pageview", "$autocapture", "$screen", "paid"][at % 5], distinct_id: `live-${n % 500}`,
        timestamp: new Date(Date.now() - (at % 40) * 1000).toISOString(),
        properties: { $session_id: session, $current_url: `https://example.com/live/${at % 30}`, $browser: "Chrome" },
      }));
      const body = JSON.stringify({ api_key: this.token, batch: [...batch, ...again] });
      const at = Date.now();
      // As an SDK does: again until it is taken.
      while (!this.ends) {
        const answer = await fetch(`${stack.directUrl}/batch/`, { method: "POST", headers: { "content-type": "application/json" }, body, signal: AbortSignal.timeout(10_000) }).catch(() => undefined);
        if (answer?.ok) { for (const { uuid } of batch) this.sent.add(uuid); this.slowest = Math.max(this.slowest, Date.now() - at); break; }
        this.refused++;
        await sleep(200);
      }
      again = batch.slice(0, 20);
      await sleep(Math.max(0, 500 - (Date.now() - at)));
    }
  }
  private async look() {
    while (!this.ends) {
      const sent = this.sent.size;
      const stored = await ask(STORED).catch(() => undefined);
      if (stored !== undefined) this.mostWaiting = Math.max(this.mostWaiting, sent - Number(stored));
      await sleep(3000);
    }
  }
  report() {
    const text = `events sent ${this.sent.size}, at most ${this.mostWaiting} waited in the log, slowest answer ${this.slowest} ms, ${this.refused} times not taken at first`;
    this.mostWaiting = this.slowest = this.refused = 0;
    return text;
  }
  async stop() { this.ends = true; await Promise.all(this.work); }
}
const STORED = "SELECT uniqExact(uuid) FROM events WHERE distinct_id LIKE 'live-%' AND timestamp > now() - INTERVAL 2 DAY";
const v7 = () => {
  const time = Date.now().toString(16).padStart(12, "0"), dice = randomBytes(9).toString("hex");
  return `${time.slice(0, 8)}-${time.slice(8)}-7${dice.slice(0, 3)}-a${dice.slice(3, 6)}-${dice.slice(6, 18)}`;
};

/** Every session, as the table has it and as its events say. */
async function compare(what: string) {
  const parts = Math.max(1, Math.ceil(EVENTS / 1_000_000));
  const started = Date.now();
  let [all, wrong] = [0, 0], first = "";
  for (let part = 0; part < parts; part++) {
    const columns = "session_id, uniqExactIf(id, event = '$pageview') AS views, uniqExactIf(id, event = '$autocapture') AS clicks, uniqExactIf(id, event = '$screen') AS screens";
    const text = `SELECT count(), countIf(sides != 3 OR lowest != highest), anyIf(concat(session_id, ' ', toString(seen)), sides != 3 OR lowest != highest) FROM (
      SELECT session_id, groupBitOr(side) AS sides, min(line) AS lowest, max(line) AS highest, groupArray((side, line)) AS seen FROM (
        SELECT 1 AS side, session_id, toString((views, clicks, screens, urls, first, last)) AS line FROM (
          SELECT ${columns}, uniqExact(p_current_url) AS urls, min(timestamp) AS first, max(timestamp) AS last
          FROM (SELECT *, p_current_url, (toDate(timestamp), distinct_id, uuid) AS id FROM events FINAL WHERE session_id != '' AND cityHash64(session_id) % ${parts} = ${part}) GROUP BY session_id)
        UNION ALL
        SELECT 2 AS side, session_id, toString((toUInt64(length(v)), toUInt64(length(c)), toUInt64(length(s)), toUInt64(length(u)), first, last)) AS line FROM (
          SELECT any(session_id) AS session_id, groupUniqArrayArray(views) AS v, groupUniqArrayArray(clicks) AS c, groupUniqArrayArray(screens) AS s, groupUniqArrayArray(urls) AS u,
            min(started_at) AS first, max(ended_at) AS last FROM sessions WHERE session_key % ${parts} = ${part} GROUP BY team_id, session_key)
      ) GROUP BY session_id) SETTINGS max_threads = 2, max_memory_usage = 1500000000`;
    const [count, bad, example] = (await ask(text)).split("\t");
    all += Number(count); wrong += Number(bad); if (Number(bad)) first ||= example ?? "";
  }
  say(`${what}: ${all} sessions compared with their events in ${seconds(started)} s, ${wrong} wrong`);
  if (wrong) problem(`${what}: ${wrong} of ${all} sessions are wrong, such as ${first.slice(0, 400)}`);
}
/** Every event that was taken is there, once. */
let sentBefore = 0;
async function complete(what: string, load: Load) {
  const sent = (sentBefore += load.sent.size);
  await until("all events are stored", 180, async () => Number(await ask(STORED)) >= sent).catch(() => undefined);
  const [unique, all] = (await ask("SELECT uniqExact(uuid), count() FROM events FINAL WHERE distinct_id LIKE 'live-%'")).split("\t").map(Number);
  say(`${what}: ${sent} events sent so far, ${unique} stored`);
  if (unique! < sent) problem(`${what}: ${sent - unique!} events are lost`);
  if (all !== unique) problem(`${what}: ${all! - unique!} events are there twice`);
}
const share = async () => {
  const [rows, sessions, parts, double] = (await ask(`SELECT sum(n), count(), (SELECT count() FROM system.parts WHERE active AND table = 'sessions' AND database = 'analytics'), countIf(n > 1)
    FROM (SELECT count() AS n FROM sessions GROUP BY team_id, apart, day, session_key, distinct_id)`)).split("\t").map(Number);
  return `${rows} rows of ${sessions} sessions in ${parts} parts, ${((100 * double!) / sessions!).toFixed(1)} % have more than one`;
};
const double = async () => Number(await ask("SELECT countIf(n > 1) / count() FROM (SELECT count() AS n FROM sessions GROUP BY team_id, apart, day, session_key, distinct_id)"));
const nudge = () => stack.sql("INSERT INTO jobs (kind) VALUES ('persons.keep_sessions');");
const filled = async () => Number(await ask("SELECT countIf(has_counts) FROM sessions_ready").catch(() => "0")) > 0;

try {
  const accounts = await seedAccounts(stack, ["Large"]);
  const team = accounts.teams[0]!;
  const start = Math.floor(Date.now() / 1000) - DAYS * 86_400;
  await stack.sql(`
    INSERT INTO persons (id, team_id, uuid, properties, is_identified, version, created_at) OVERRIDING SYSTEM VALUE
    SELECT 10000000 + n, ${team.id}, ('00000000-0000-4000-8000-' || lpad(to_hex(n), 12, '0'))::uuid,
      jsonb_build_object('email', 'user-' || n || '@example.com', 'plan', (ARRAY['free', 'free', 'free', 'pro', 'team'])[1 + n % 5]),
      true, 1700000000000000 + n, now() - (n * 7919::bigint % ${PERSONS}) * interval '10 seconds' FROM generate_series(0, ${PERSONS - 1}) AS n;
    INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
    SELECT ${team.id}, 'user-' || n, 10000000 + n, 1700000000000000 + n FROM generate_series(0, ${PERSONS - 1}) AS n;
    SELECT setval(pg_get_serial_sequence('persons', 'id'), 11000000);`);
  await stack.sql("VACUUM ANALYZE persons, person_distinct_ids;");
  await ask(`INSERT INTO persons (team_id, id, properties, is_identified, created_at, version, is_deleted)
    SELECT team_id, uuid, properties, is_identified, created_at, version, 0 FROM postgresql('{postgres}', 'analytics', 'persons', 'analytics', 'dev')`);
  const text = readFileSync(new URL("../../crates/query/tests/insight_speed.sql", import.meta.url), "utf8").split("\nSETTINGS ")[0]!;
  const insert = async (from: number, count: number, total: number, start: number, length: number, change = (sql: string) => sql) => {
    const numbers: Record<string, number> = { team: team.id, from, count, total, start, seconds: length };
    const sql = change(text.replaceAll(/\{(\w+):\w+\}/g, (_, name) => String(numbers[name])));
    const settings = " SETTINGS max_block_size = 25000, min_insert_block_size_rows = 25000, max_threads = 2, max_memory_usage = 2500000000, max_partitions_per_insert_block = 0, insert_allow_materialized_columns = 1";
    for (let left = 4; ; left--) {
      try { await ask(sql + settings); return; } catch (error) { if (!left) throw error; say(`again: ${String(error).slice(0, 200)}`); await sleep(10_000); }
    }
  };
  let next = 0;
  await Promise.all(Array.from({ length: 4 }, async () => {
    for (let at = next; at < EVENTS; at = next) { next += 250_000; await insert(at, Math.min(250_000, EVENTS - at), EVENTS, start, DAYS * 86_400); }
  }));
  // One day with more than half a million events, and a session of 100,000 page views.
  const dense = start + 40 * 86_400;
  if (!crash) for (let part = 0; part < 6; part++) await insert(EVENTS + part * 100_000, 100_000, EVENTS + 600_000, dense - Math.floor(EVENTS / (EVENTS + 600_000) * 80_000), 80_000);
  await ask(`INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties, person_id, session_id, version)
    SELECT ${team.id}, generateUUIDv4(number), '$pageview', 'user-7', toDateTime64(${dense}, 6, 'UTC') + number / 2, now64(6), concat('{"$current_url":"https://example.com/', toString(number % 5000), '"}'),
      '${person(7)}', 'one very long session', 1 FROM numbers(100000)`);
  say(`filled: ${await ask("SELECT concat(toString(count()), ' events, most in a day ', toString((SELECT max(n) FROM (SELECT count() AS n FROM events GROUP BY toDate(timestamp))))) FROM events")}; ${await share()}`);
  if (await filled()) say("(this version has counts already)");

  // From here on like a small server.
  await run("docker", ["update", "--memory", "2g", "--memory-swap", "2g", `${LANE}-test-clickhouse`]);
  await stack.limit({ cpus: 2, memoryMb: 4096 });
  for (const service of ["app", "postgres", "clickhouse"] as const) await stack.kill(service);
  for (const service of ["postgres", "clickhouse", "app"] as const) { await stack.startService(service); await stack.ready(service, 300); }

  const headers = { authorization: `Bearer ${accounts.apiKey}`, "content-type": "application/json" };
  const call = async (method: string, path: string, body?: unknown): Promise<{ status: number; body: any }> => {
    const answer = await fetch(`${stack.directUrl}${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(150_000) });
    const text = await answer.text();
    try { return { status: answer.status, body: JSON.parse(text) }; } catch { return { status: answer.status, body: text }; }
  };

  if (crash) await crashes(team.id, call); else await update(team, call);
  const kills = stack.outOfMemoryKills();
  if (kills) problem(`${kills} processes were killed for lack of memory`);
  const log = (await stack.logs("app", 4000)).split("\n").filter((line) => /ERROR|panicked/.test(line) && !/UnknownIssuer|no counts/.test(line));
  for (const line of [...new Set(log.map((line) => line.slice(28, 330)))].slice(0, 12)) say(`log: ${line}`);

  type Call = typeof call;
  async function update(team: { id: number; token: string }, call: Call) {
    const time = new Date(Date.now() - 60_000).toISOString(), month = new Date(Date.now() - 30 * 86_400_000).toISOString();
    const pro = { type: "person", key: "plan", value: ["pro"], operator: "exact" };
    const chrome = { type: "event", key: "$browser", value: ["Chrome"], operator: "exact" };
    const rare = [{ type: "event", key: "$pathname", value: ["/product/80"], operator: "exact" }, { type: "person", key: "plan", value: ["team"], operator: "exact" }];
    const select = ["session_id", "$start_timestamp", "$end_timestamp", "$session_duration", "$pageview_count", "$autocapture_count", "$screen_count", "$num_uniq_urls"];
    const lists: [string, Json][] = [
      ["newest", {}],
      ["by views", { orderBy: ["$pageview_count DESC"] }],
      ["by clicks", { orderBy: ["$autocapture_count DESC"] }],
      ["more than 6 views", { properties: [{ type: "session", key: "$pageview_count", value: 6, operator: "gt" }] }],
      ["event and person", { properties: [chrome, pro] }],
      ["event and person, page 50", { properties: [chrome, pro], offset: 5000 }],
      ["rare event and person", { properties: rare }],
      ["rare event, by start, page 6", { orderBy: ["$start_timestamp DESC"], properties: rare.slice(0, 1), offset: 500 }],
      ["event and person, by views", { orderBy: ["$pageview_count DESC"], properties: [chrome, pro] }],
      ["event and person, by duration", { orderBy: ["$session_duration DESC"], properties: [chrome, pro] }],
    ];
    const answers = new Map<string, string>();
    const measure = async (when: string, chosen = lists) => {
      for (const [name, more] of chosen) {
        const taken: string[] = [];
        for (let round = 0; round < 2; round++) {
          const at = Date.now();
          const answer = await call("POST", `/api/environments/${team.id}/query/`, { refresh: "force_blocking",
            query: { kind: "SessionsQuery", select, properties: [], orderBy: ["$end_timestamp DESC"], after: month, before: time, limit: 100, ...more } }).catch((error) => ({ status: 0, body: String(error) }));
          taken.push(seconds(at));
          if (answer.status !== 200) { (when === "before" ? say : problem)(`${when}, ${name}: ${answer.status} ${JSON.stringify(answer.body).slice(0, 200)}`); continue; }
          // Which of those with the same number come first is not said.
          const rows = answer.body.results as unknown[][];
          const place = /by (views|clicks|duration)/.exec(name)?.[1];
          const seen = JSON.stringify(place ? rows.map((row) => row[place === "views" ? 4 : place === "clicks" ? 5 : 3]) : rows);
          const before = answers.get(name);
          if (rows.length === 0) problem(`${when}, ${name}: no rows`);
          if (before === undefined) answers.set(name, seen);
          else if (before !== seen) problem(`${when}, ${name}: another answer than before: ${firstDifference(before, seen)}`);
        }
        say(`| ${when} | ${name} | ${taken.join(" s | ")} s |`);
      }
    };
    await measure("before");
    const load = new Load(team.token, []);
    load.start();
    await sleep(30_000);
    say(`before the update: ${load.report()}; ClickHouse held ${worst()} MB at most`);

    await stack.stopApp();
    install(to!);
    const since = await now(), at = Date.now();
    await stack.startService("app");
    await stack.ready("app", 300);
    say(`the new version was ready after ${seconds(at)} s: ${await queries(since, "ALTER TABLE sessions%")}`);
    await nudge();
    // Lists while it works. Each one a few times at most, since they take long.
    const listing = (async () => { for (let round = 0; round < 2 && !(await filled()); round++) await measure(`during ${round + 1}`, lists.slice(1, 6)); })();
    await until("all sessions have their counts", 2400, filled);
    say(`filled after ${seconds(at)} s; ClickHouse held ${worst()} MB at most; inserts into sessions: ${await queries(since, "INSERT INTO sessions %")}`);
    say(`inserts of events in this time: ${await queries(since, "INSERT INTO events %")}`);
    say(`merges of the job: ${await queries(since, "OPTIMIZE TABLE sessions %")}`);
    say(`${load.report()}; ${await share()}`);
    // Without its merges, all sessions would have two rows for good, and lists would take twice as long.
    if ((await double()) > 0.05) problem("many sessions have more than one row");
    await listing;
    // The app asks again after some seconds.
    await sleep(5000);
    await measure("right after");
    say(await share());
    await sleep(60_000);
    say(`a minute later: ${await share()}`);
    await measure("later");
    await load.stop();
    await complete("after the update", load);
    await compare("after the update");
    say(`ClickHouse held ${worst()} MB at most since then`);
    say(`the sets take ${await ask("SELECT arrayStringConcat(groupArray(concat(column, ' ', formatReadableSize(size))), ', ') FROM (SELECT column, sum(column_data_compressed_bytes) AS size FROM system.parts_columns WHERE active AND table = 'sessions' AND column IN ('views', 'clicks', 'screens', 'urls', 'pages') GROUP BY column)")}`);
  }

  async function crashes(id: number, call: Call) {
    const old = (await ask("SELECT session_id FROM (SELECT DISTINCT session_id FROM events WHERE session_id != 'one very long session' AND cityHash64(session_id) % 97 = 0) LIMIT 600")).split("\n");
    const file = (name: string) => readFileSync(new URL(`../../migrations/clickhouse/${name}.sql`, import.meta.url), "utf8").replaceAll(/^\s*--.*$/gm, "");
    const statements = file("0015_session_counts").split(";").map((part) => part.trim()).filter(Boolean);
    const view = file("0013_sessions").split("TO sessions AS\n")[1]!.trim().replace(/;$/, "");
    if (statements.length !== 3) throw new Error(`0015 has ${statements.length} statements`);
    /** The table as v0.2.1 leaves it. The app must not be running. */
    const before = async () => {
      await ask(`ALTER TABLE sessions_from_events MODIFY QUERY ${view}`);
      await ask("ALTER TABLE sessions DROP COLUMN IF EXISTS views, DROP COLUMN IF EXISTS clicks, DROP COLUMN IF EXISTS screens, DROP COLUMN IF EXISTS urls SETTINGS mutations_sync = 2");
      await ask("TRUNCATE TABLE sessions_ready");
      await ask("ALTER TABLE sessions_ready DROP COLUMN IF EXISTS has_counts SETTINGS mutations_sync = 2");
      await ask("INSERT INTO sessions_ready VALUES (now64(6, 'UTC'))");
      await ask("ALTER TABLE schema_migrations DELETE WHERE name = '0015_session_counts' SETTINGS mutations_sync = 2");
    };
    const stop = async () => {
      await stack.kill("app").catch(() => undefined);
      // The lock of a job that nobody runs any more ends by itself after a while.
      await stack.sql("UPDATE jobs SET locked_until = now() WHERE state = 'running';");
    };
    const begin = () => stack.startService("app");
    const seen = async (what: string, sql: string) => until(what, 240, async () => Number(await ask(sql)) > 0);
    const FILLING = "SELECT count() FROM system.processes WHERE query LIKE 'INSERT INTO sessions %'";
    const HAS_NEW = "SELECT count() FROM system.columns WHERE database = 'analytics' AND table = 'sessions' AND name = 'views'";
    const cases: [string, (load: Load) => Promise<unknown>][] = [
      ["stopped after the 1st statement", async () => { await ask(statements[0]!); await begin(); }],
      ["stopped after the 2nd statement", async () => { await ask(statements[0]!); await ask(statements[1]!); await begin(); }],
      ["stopped after the 3rd, before it was noted", async () => { for (const one of statements) await ask(one); await begin(); }],
      ["stopped while it migrates", async () => { await begin(); await seen("the first new column", HAS_NEW); await stop(); await begin(); }],
      ["stopped three times during an insert of the job", async () => {
        await begin();
        for (let time = 0; time < 3; time++) {
          await stack.ready("app", 300); await nudge();
          await seen("an insert of the job", FILLING); await sleep(time * 300);
          await stop(); await begin();
        }
      }],
      ["stopped while the job merges", async () => {
        await begin(); await stack.ready("app", 300); await nudge();
        const merging = "SELECT count() FROM system.processes WHERE query LIKE 'OPTIMIZE TABLE sessions %'";
        while (Number(await ask(merging)) === 0) if (await filled()) { problem("it merged too fast to be stopped"); return; }
        await stop();
        if (await filled()) problem("it was done before it was stopped");
        await begin();
      }],
      ["stopped right before the end", async () => {
        await begin(); await stack.ready("app", 300);
        // It adds everything, and then cannot say so.
        await ask("ALTER TABLE sessions_ready ADD CONSTRAINT never CHECK NOT has_counts");
        await nudge();
        await until("the job has done all but the last", 600, async () => Number(await ask("SYSTEM FLUSH LOGS query_log").then(() => ask("SELECT count() FROM system.query_log WHERE query LIKE 'INSERT INTO sessions_ready (ready_at, has_counts)%' AND exception_code != 0 AND event_time > now() - 300"))) > 0);
        if (await filled()) problem("it was not stopped before the end");
        await stop();
        await ask("ALTER TABLE sessions_ready DROP CONSTRAINT never");
        await begin();
      }],
      ["ClickHouse stopped during an insert of the job", async () => {
        await begin(); await stack.ready("app", 300); await nudge();
        await seen("an insert of the job", FILLING);
        await stack.kill("clickhouse"); await stack.startService("clickhouse"); await stack.ready("clickhouse", 300);
      }],
    ];
    let victim = 100;
    for (const [name, crash] of cases) {
      if (values.only && !new RegExp(values.only).test(name)) continue;
      const load = new Load(team.token, old);
      load.start();
      await stop();
      await before();
      const at = Date.now(), since = await now();
      await crash(load);
      await stack.ready("app", 300);
      // Right afterwards, before the job had time.
      const gone = Array.from({ length: 30 }, () => victim++), merged = Array.from({ length: 10 }, () => victim++);
      const insist = async (path: string, body: Json) => {
        for (let left = 100; ; left--) {
          const answer = await call("POST", `/api/projects/${id}/persons/${path}`, body).catch((error) => ({ status: 0, body: String(error) }));
          if (answer.status >= 200 && answer.status < 300) return;
          if (!left) { problem(`${name}: ${path}: ${answer.status} ${JSON.stringify(answer.body).slice(0, 200)}`); return; }
          await sleep(1000);
        }
      };
      await insist("bulk_delete/", { ids: gone.map(person), delete_events: true });
      await insist(`${person(merged[0]!)}/merge/`, { ids: merged.slice(1).map(person) });
      await nudge();
      await until("all sessions have their counts", 900, filled);
      const quick = seconds(at);
      const ids = gone.map((n) => `'user-${n}'`).join(", ");
      await until("the events of the deleted persons are gone", 900, async () => {
        await stack.sql("UPDATE jobs SET run_at = now() WHERE state = 'ready' AND run_at < now() + interval '10 minutes' AND (kind LIKE 'persons.%' OR kind LIKE 'data.%');");
        return Number(await ask(`SELECT count() FROM events WHERE distinct_id IN (${ids})`)) === 0;
      });
      await load.stop();
      await complete(name, load);
      await nudge();
      await until("nothing is marked", 600, async () => Number(await ask("SELECT count() FROM sessions_changed")) === 0);
      say(`${name}: counts after ${quick} s, all quiet after ${seconds(at)} s; failed inserts ${await queries(since, "INSERT INTO sessions %")}`);
      await compare(name);
    }
  }
  function firstDifference(a: string, b: string) {
    let at = 0;
    while (a[at] === b[at]) at++;
    return `${a.slice(Math.max(0, at - 90), at + 90)} … ${b.slice(Math.max(0, at - 90), at + 90)}`;
  }
} catch (error) {
  console.log(await stack.state());
  problem(String(error).slice(0, 1500));
} finally {
  clearInterval(watching);
  await Stack.clean();
}
console.log(problems.length === 0 ? "counts: ok" : `counts: ${problems.length} problems`);
process.exit(problems.length === 0 ? 0 : 1);
