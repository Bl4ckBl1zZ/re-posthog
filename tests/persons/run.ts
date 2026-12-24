// How long people wait on the pages of persons and groups in a large project, and if the
// jobs and the outbox keep up, while events with $identify arrive.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { app, finish, millions, only, quick } from "../../tools/test/lib/options.ts";
import { Sampler } from "../../tools/test/lib/sampler.ts";
import { seedAccounts, seedFlags, LOAD_FLAGS } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack, until } from "../../tools/test/lib/stack.ts";
import { missing } from "./missing.ts";
import { personUuid, seedLarge, type Size } from "./seed.ts";
import { Traffic } from "./traffic.ts";

const SIZE: Size = quick
  ? { persons: 20_000, groups: 1_000, events: 200_000, overrides: 10_000 }
  : { persons: 1_000_000, groups: 40_000, events: millions * 1_000_000 || 15_000_000, overrides: 300_000 };
/** Nobody waits longer than this. */
const MOST_MS = 2000;
const RATE = 500;
const LIMITS = { cpus: 2, memoryMb: 4096 };

const directory = results("persons");
const problems: string[] = [];
const say = (line: string) => {
  console.log(line);
  // At once, so that a run that is cut off leaves what it has.
  appendFileSync(join(directory, "report.md"), `${line}\n`);
};
const began = Date.now();
/** Seconds that are left until a job may take no longer, so that the checks at the end still fit in
 * the hour that a VM lives. */
const left = (minute: number) => minute * 60 - (Date.now() - began) / 1000;
const clock = () => `${((Date.now() - began) / 1000).toFixed(0)} s`;

const stack = await Stack.start({ ...app, diskGb: 30 });
async function lookAtJobs() {
  const [all, turn, changes, running, newest] = await Promise.all([
    stack.sql(`SELECT 'job ' || id || ' ' || kind || ' ' || state || ', attempt ' || attempt || ', asked ' || extract(epoch FROM now() - created_at)::int || ' s ago, runs again in ' ||
      greatest(0, extract(epoch FROM run_at - now())::int) || ' s, last error: ' || coalesce(last_error, '-') FROM jobs WHERE kind LIKE 'persons.%' AND (state IN ('ready', 'running') AND (run_at <= now() OR kind = 'persons.delete_events' OR attempt > 0)
      OR finished_at > now() - INTERVAL '31 seconds') ORDER BY id LIMIT 14;`),
    stack.sql(`SELECT 'turn: ' || CASE WHEN l.granted THEN 'held' ELSE 'wanted' END || ' by ' || l.pid || ' for ' || extract(epoch FROM now() - a.backend_start)::int || ' s, last statement ' ||
      extract(epoch FROM now() - a.query_start)::int || ' s ago: ' || left(regexp_replace(a.query, '\\s+', ' ', 'g'), 90) FROM pg_locks l JOIN pg_stat_activity a USING (pid) WHERE l.locktype = 'advisory'
      UNION ALL SELECT 'asks for its turn: ' || pid || ' for ' || extract(epoch FROM now() - backend_start)::int || ' s' FROM pg_stat_activity
      WHERE query LIKE 'SELECT pg_try_advisory_lock%' AND pid NOT IN (SELECT pid FROM pg_locks WHERE locktype = 'advisory');`),
    stack.analytics("SELECT concat('change of ', table, ', ', toString(dateDiff('second', create_time, now())), ' s, parts left ', toString(parts_to_do), ', ', latest_fail_reason, ' ', substring(replaceRegexpAll(command, '\\\\s+', ' '), 1, 110)) FROM system.mutations WHERE NOT is_done LIMIT 5"),
    stack.analytics("SELECT concat('runs ', toString(round(elapsed, 1)), ' s, ', toString(read_rows), ' of ', toString(total_rows_approx), ' rows: ', substring(replaceRegexpAll(query, '\\\\s+', ' '), 1, 110)) FROM system.processes WHERE elapsed > 2 AND query NOT LIKE '%system.processes%' LIMIT 5"),
    stack.analytics("SELECT concat('newest event ', toString(dateDiff('second', max(timestamp), now())), ' s old, parts of events ', (SELECT toString(count()) FROM system.parts WHERE active AND table = 'events')) FROM events WHERE timestamp > now() - INTERVAL 1 HOUR AND timestamp <= now()"),
  ].map((answer) => answer.catch((error) => `cannot look: ${String(error).slice(0, 200)}`)));
  console.log([`[${clock()}]`, ...[newest, all, turn, changes, running].flatMap((text) => text.trim().split("\n")).filter(Boolean)].join("\n    ").slice(0, 3500));
}
try {
  const accounts = await seedAccounts(stack, ["Large", "Second", "Third", "Fourth"]);
  const [team] = accounts.teams;
  await seedFlags(stack, team, LOAD_FLAGS);
  await seedLarge(stack, accounts, SIZE);
  // From here on like the server that it is for, with empty caches.
  await stack.limit(LIMITS);
  for (const service of ["app", "postgres", "clickhouse"] as const) await stack.kill(service);
  for (const service of ["postgres", "clickhouse", "app"] as const) {
    await stack.startService(service);
    await stack.ready(service, 120);
  }
  say(`seeded after ${clock()}: ${JSON.stringify(SIZE)}`);
  const sizes = await stack.sql(`SELECT relname || ' ' || pg_size_pretty(pg_total_relation_size(oid)) FROM pg_class
    WHERE relname IN ('persons', 'person_distinct_ids', 'groups') ORDER BY 1;`);
  say(`Postgres: ${sizes.trim().replaceAll("\n", ", ")}`);

  // An update of a server with this many persons waits for it.
  const search = readFileSync(new URL("../../migrations/postgres/0033_person_search.sql", import.meta.url), "utf8");
  await stack.sql("ALTER TABLE persons DROP COLUMN search;");
  const updating = Date.now();
  await stack.sql(search);
  say(`migration of the search: ${((Date.now() - updating) / 1000).toFixed(0)} s`);
  await stack.sql("VACUUM ANALYZE persons;");

  const headers = { authorization: `Bearer ${accounts.apiKey}`, "content-type": "application/json" };
  const base = `${stack.directUrl}/api/projects/${team.id}`;
  const queries = `${stack.directUrl}/api/environments/${team.id}/query/`;
  type Answer = { status: number; ms: number; body: any };
  const call = async (method: string, path: string, body?: unknown): Promise<Answer> => {
    const start = performance.now();
    const response = await fetch(path.startsWith("http") ? path.replace(stack.url, stack.directUrl) : base + path, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(60_000),
    });
    const text = await response.text();
    return { status: response.status, ms: performance.now() - start, body: text ? JSON.parse(text) : null };
  };

  /** CPU time of this machine so far: what other guests of its host took, and all. */
  const cpu = () => {
    const ticks = readFileSync("/proc/stat", "utf8").split("\n")[0].trim().split(/\s+/).slice(1, 9).map(Number);
    return { stolen: ticks[7], all: ticks.reduce((sum, one) => sum + one, 0) };
  };
  const stolenSince = (before: { stolen: number; all: number }) => {
    const after = cpu();
    return Math.round(((after.stolen - before.stolen) * 100) / Math.max(1, after.all - before.all));
  };

  const measured: Record<string, { times: number[]; note: string }> = {};
  /** Each time of slow ones, for after the table. */
  const slow: string[] = [];
  const saySlow = () => {
    if (slow.length) say(`\n${slow.splice(0).join("\n")}`);
  };
  /** `check` says what is wrong with an answer. */
  const measure = async (name: string, times: number, make: (round: number) => Promise<Answer>, check?: (body: any) => string | undefined) => {
    // `--only group:` measures just the pages with that in their name.
    if (only && !name.includes(only)) return;
    const entry = (measured[name] = { times: [] as number[], note: "" });
    const before = cpu();
    for (let round = 0; round < times; round++) {
      try {
        const answer = await make(round);
        entry.times.push(answer.ms);
        const wrong = answer.status >= 300 ? `status ${answer.status} ${JSON.stringify(answer.body).slice(0, 200)}` : check?.(answer.body);
        if (wrong) entry.note = wrong;
      } catch (error) {
        entry.note = String(error);
        entry.times.push(60_000);
      }
    }
    const sorted = [...entry.times].sort((a, b) => a - b);
    const [median, most] = [sorted[Math.floor(sorted.length / 2)], sorted.at(-1) ?? 0];
    say(`| ${name} | ${median.toFixed(0)} | ${most.toFixed(0)} | ${stolenSince(before)} | ${entry.note} |`);
    // One slow of many is a wait, all of them slow can be the machine.
    if (most > MOST_MS / 2) slow.push(`- ${name}, each in ms: ${entry.times.map((ms) => ms.toFixed(0)).join(", ")}`);
    if (entry.note) problems.push(`${name}: ${entry.note}`);
    if (most > MOST_MS) problems.push(`${name} took ${most.toFixed(0)} ms`);
  };
  const some = (round: number) => 2 * Math.floor(((round * 7919 + 13) % 9973) / 9973 * (SIZE.persons / 2 - 200) + 100);
  const uuidOf = async (n: number) => (await stack.sql(`SELECT ${personUuid.replace("n)", `${n})`)};`)).trim();
  const count = (wanted: number) => (body: any) =>
    body.results.length === wanted ? undefined : `${body.results.length} rows, not ${wanted}`;
  const some_rows = (body: any) => (body.results.length > 0 ? undefined : "no rows");
  // With few events, many persons have none. Then one of those that are asked for must have some.
  const rowsOfPersons: Record<string, number> = {};
  const persons_rows = (name: string) => (body: any) => {
    rowsOfPersons[name] = (rowsOfPersons[name] ?? 0) + body.results.length;
    return SIZE.events >= 10 * SIZE.persons ? some_rows(body) : undefined;
  };
  const filter = (key: string, value: unknown, operator = "exact") =>
    `properties=${encodeURIComponent(JSON.stringify([{ type: "person", key, value, operator }]))}`;
  const run = (query: object) => call("POST", queries, { query, refresh: "force_blocking" });

  const pages = async (rounds: number) => {
    say("| | median ms | most ms | % of the CPU taken by other guests | |\n|---|---|---|---|---|");
    await measure("list", rounds, () => call("GET", "/persons/"), count(100));
    let next = (await call("GET", "/persons/")).body.next as string;
    await measure("list, next pages", rounds, async () => {
      const answer = await call("GET", next);
      next = answer.body.next;
      return answer;
    }, count(100));
    await measure("search: whole e-mail address", rounds, (n) => call("GET", `/persons/?search=person-${some(n)}@company-${some(n) % 5000}.example`), count(1));
    await measure("search: part of few addresses", rounds, (n) => call("GET", `/persons/?search=son-${some(n)}@`), count(1));
    await measure("search: part of many addresses", rounds, (n) => call("GET", `/persons/?search=company-${1 + (n % 9)}`), count(100));
    await measure("search: distinct id", rounds, (n) => call("GET", `/persons/?search=user-${some(n)}`), count(1));
    await measure("search: nothing fits", rounds, (n) => call("GET", `/persons/?search=nothing-${n}-here`), count(0));
    await measure("search: two letters, nothing fits", Math.min(rounds, 3), () => call("GET", "/persons/?search=%C3%BC%C3%BC"), count(0));
    await measure("search: one letter", rounds, (n) => call("GET", `/persons/?search=${"abcdef"[n % 6]}`), count(100));
    await measure("exact e-mail address", rounds, (n) => call("GET", `/persons/?email=person-${some(n)}@company-${some(n) % 5000}.example`), count(1));
    await measure("exact distinct id", rounds, (n) => call("GET", `/persons/?distinct_id=user-${some(n)}`), count(1));
    await measure("filter: many", rounds, (n) => call("GET", `/persons/?${filter("plan", [["free", "team", "business"][n % 3]])}`), count(100));
    await measure("filter: few", rounds, (n) => call("GET", `/persons/?${filter("email", `son-${some(n)}@`, "icontains")}`), count(1));
    await measure("filter: none", rounds, (n) => call("GET", `/persons/?${filter("plan", [`none-${n}`])}`), count(0));
    await measure("filter and search", rounds, (n) => call("GET", `/persons/?${filter("plan", ["free"])}&search=company-${n}`), some_rows);
    await measure("groups", rounds, (n) => call("GET", `/groups/?group_type_index=${n % 5}`), count(100));
    await measure("groups: search", rounds, (n) => call("GET", `/groups/?group_type_index=${n % 5}&search=nothing-${n}`), count(0));
    const uuids = await Promise.all(Array.from({ length: rounds }, (_, n) => uuidOf(some(n))));
    await measure("person", rounds, (n) => call("GET", `/persons/${uuids[n]}/`));
    await measure("person: events", rounds, (n) => run({ kind: "EventsQuery", select: ["uuid", "event", "timestamp", "distinct_id", "properties.$current_url", "properties"],
      orderBy: ["timestamp DESC"], after: "-30d", limit: 100, personId: uuids[n] }), persons_rows("person: events"));
    await measure("person: events of all time", rounds, (n) => run({ kind: "EventsQuery", select: ["uuid", "event", "timestamp"],
      orderBy: ["timestamp DESC"], after: "all", limit: 100, personId: uuids[n] }), persons_rows("person: events of all time"));
    await measure("person: recordings", rounds, (n) => call("GET", `/session_recordings?person_id=${uuids[n]}&date_from=all`));
    await measure("person: cohorts", rounds, (n) => call("GET", `/persons/${uuids[n]}/cohorts/`));
    await measure("person: flags", rounds, (n) => call("GET", `/feature_flags/evaluation_reasons/?distinct_id=user-${some(n)}`));
    await measure("group: events", rounds, (n) => run({ kind: "EventsQuery", select: ["uuid", "event", "timestamp"], orderBy: ["timestamp DESC"], after: "-30d", limit: 100,
      fixedProperties: [{ type: "group", key: "$group_key", group_type_index: 0, value: `group-${1 + n * 97}`, operator: "exact" }] }), some_rows);
    // As the page does it: first who, then their names.
    await measure("group: people", rounds, async (n) => {
      const people = await run({ kind: "HogQLQuery", query: `SELECT toString(person_id) AS person, argMax(distinct_id, timestamp) AS id, max(timestamp) AS last, count() AS events
          FROM events WHERE $group_0 = {key} AND timestamp > now() - INTERVAL 90 DAY
          GROUP BY person ORDER BY last DESC LIMIT 500`, values: { key: `group-${1 + n * 97}` } });
      if (people.status !== 200) return people;
      const names = await run({ kind: "HogQLQuery", query: "SELECT toString(id), properties.email, properties.name FROM persons WHERE id IN {ids} LIMIT 500",
        values: { ids: people.body.results.map(([id]: [string]) => id) } });
      return { ...names, ms: people.ms + names.ms };
    }, some_rows);
  };

  const outbox = () => stack.sql("SELECT count(*) || ' ' || coalesce(extract(epoch FROM clock_timestamp())::bigint - min((payload->>'version')::bigint) / 1000000, 0) FROM person_outbox;");
  let [mostRows, mostLag, sampling] = [0, 0, true];
  const watch = (async () => {
    while (sampling) {
      const [rows, lag] = (await outbox().catch(() => "0 0")).split(" ").map(Number);
      [mostRows, mostLag] = [Math.max(mostRows, rows), Math.max(mostLag, lag)];
      await sleep(3000);
    }
  })();
  // What the jobs do, every 30 s: all that comes back from a VM is the output.
  const jobs = (async () => {
    while (sampling) {
      for (let second = 0; second < 30 && sampling; second++) await sleep(1000);
      if (sampling) await lookAtJobs();
    }
  })();
  const sampler = new Sampler(stack, directory, 1);
  await sampler.begin();
  const traffic = new Traffic(stack.directUrl, team, SIZE.persons);
  traffic.start(RATE);
  let [afterDeletes, sentBefore] = [Date.now(), 0];
  const deletedAt = new Map<string, number>();
  const start = Date.now();
  await sleep(10_000);
  say(`\n## Pages, with ${RATE} events a second\n`);
  await pages(8);
  saySlow();
  if (!only) for (const name of ["person: events", "person: events of all time"]) if (!rowsOfPersons[name]) problems.push(`${name}: no rows for any person`);

  if (!only) {
    const [changing, changesBegan] = [cpu(), Date.now()];
    say("\n## Changes\n\n| | median ms | most ms | % of the CPU taken by other guests | |\n|---|---|---|---|---|");
    const targets = await Promise.all(Array.from({ length: 40 }, (_, n) => uuidOf(some(n + 100))));
    await measure("set a property", 8, (n) => call("POST", `/persons/${targets[n]}/update_property/`, { key: "note", value: n }));
    await measure("merge", 8, (n) => call("POST", `/persons/${targets[n]}/merge/`, { ids: [targets[n + 8]] }),
      (body) => (body.distinct_ids.length >= 4 ? undefined : `${body.distinct_ids.length} ids`));
    await measure("split", 8, (n) => call("POST", `/persons/${targets[n]}/split/`, { distinct_ids_to_split: [`user-${some(n + 108)}`] }));
    /** Notes who is deleted, and when that was answered. */
    const deleting = async (persons: string, work: () => Promise<Answer>) => {
      const ids = (await stack.sql(`SELECT d.distinct_id FROM person_distinct_ids d JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id
        WHERE p.team_id = ${team.id} AND ${persons};`)).trim().split("\n").filter(Boolean);
      const answer = await work();
      for (const id of ids) deletedAt.set(id, Date.now());
      return answer;
    };
    await measure("delete with events", 8, (n) => deleting(`p.uuid = '${targets[n + 16]}'`, () => call("DELETE", `/persons/${targets[n + 16]}/?delete_events=true`)));
    await measure("delete 1,000 with events", 2, (n) => {
      const distinct_ids = Array.from({ length: 1000 }, (_, index) => `user-${some(n * 1000 + index + 500)}`);
      const persons = `p.id IN (SELECT person_id FROM person_distinct_ids WHERE team_id = ${team.id} AND distinct_id IN (${distinct_ids.map((id) => `'${id}'`).join(",")}))`;
      return deleting(persons, () => call("POST", "/persons/bulk_delete/", { distinct_ids, delete_events: true }));
    });

    [afterDeletes, sentBefore] = [Date.now(), traffic.sent];
    const asked = afterDeletes;
    const stolen = stolenSince(changing);
    saySlow();
    say(`\nDuring the changes, other guests of the host took ${stolen} % of the CPU time. ${stolen < 5 ? "That does not explain slow times; a slow disk is not measured here" : "The times CANNOT be compared with those of other runs"}.`);
    const waits = (await stack.logs("app", 5000)).replace(/\x1b\[[0-9;]*m/g, "").split("\n").filter((line) => line.includes("slow statement") && Date.parse(line.split(" ")[0]) >= changesBegan)
      .map((line) => ({ at: line.slice(11, 23), seconds: Number(/elapsed_secs=([\d.]+)/.exec(line)?.[1] ?? 0), what: /summary="([^"]*)"/.exec(line)?.[1] }))
      .sort((a, b) => b.seconds - a.seconds);
    say(`Statements of the app over 1 s meanwhile: ${waits.length}. The slowest: ${waits.slice(0, 6).map((one) => `${one.at} ${one.seconds.toFixed(1)} s ${one.what}`).join("; ") || "none"}.`);
    say("\n## Jobs, with the same events\n");
    const job = async (kind: string, minutes: number) => {
      const from = Date.now();
      await stack.sql(`INSERT INTO jobs (kind) VALUES ('${kind}') ON CONFLICT DO NOTHING;`);
      await done(kind, minutes);
      say(`- ${kind}: ${((Date.now() - from) / 1000).toFixed(0)} s`);
    };
    const done = async (kind: string, minutes: number) => {
      const state = async () => stack.sql(`SELECT count(*) FILTER (WHERE state IN ('ready', 'running')), count(*) FILTER (WHERE attempt > 1 OR state = 'failed'),
        coalesce(max(last_error), '') FROM jobs WHERE kind = '${kind}' AND created_at > to_timestamp(${start / 1000});`);
      await until(`${kind} is done`, minutes * 60, async () => (await state()).startsWith("0|"));
      const [, failures, error] = (await state()).trim().split("|");
      if (failures !== "0") problems.push(`${kind} was tried again: ${error}`);
    };
    const took = () => ((Date.now() - asked) / 1000).toFixed(0);
    // Slow is a finding, but stuck or lost would be worse: so it goes on to the real end.
    const isDone = await done("persons.delete_events", 10).then(() => true, async (error) => {
      problems.push(String(error));
      return done("persons.delete_events", Math.max(0, left(37)) / 60).then(() => true, () => false);
    });
    if (!isDone) problems.push(`persons.delete_events was still not done ${took()} s after the last request`);
    say(`- events of ${2016} deleted persons: ${isDone ? "" : "NOT done "}${took()} s after the last request`);
    const gone = Array.from({ length: 2 }, (_, n) => Array.from({ length: 1000 }, (_, index) => `'user-${some(n * 1000 + index + 500)}'`)).flat().join(",");
    const old = await stack.analytics(`SELECT count(), uniqExact(distinct_id) FROM events WHERE team_id = ${team.id} AND distinct_id IN (${gone}) AND NOT has(JSONExtractKeys(properties), 'live')`);
    say(`- of the 2,000 deleted at once, events from before are left: ${old.trim().replace("\t", " of persons: ")}`);
    if (isDone && !old.startsWith("0\t")) problems.push(`events of deleted persons are left: ${old.trim()}`);
    const rest = await stack.analytics(`SELECT count() FROM events WHERE team_id = ${team.id} AND distinct_id = 'user-${some(500)}' AND NOT has(JSONExtractKeys(properties), 'live')`);
    if (isDone && rest.trim() !== "0") problems.push(`${rest.trim()} events of a deleted person are left`);
    const overrides = () => stack.analytics("SELECT count() FROM person_overrides FINAL WHERE version = 1700000000000000");
    const before = Number(await overrides());
    const all = Number(await stack.analytics("SELECT count() FROM person_overrides FINAL"));
    // Pages must not suffer from a job either.
    const during = (async () => {
      await sleep(2000);
      for (let round = 0; round < 10; round++) {
        const list = await call("GET", "/persons/");
        const events = await run({ kind: "EventsQuery", select: ["uuid", "event", "timestamp"], orderBy: ["timestamp DESC"], after: "-30d", limit: 100, personId: targets[30] });
        const slow = Math.max(list.ms, events.ms);
        if (slow > MOST_MS) problems.push(`during the fold: list ${list.ms.toFixed(0)} ms, events ${events.ms.toFixed(0)} ms`);
        await sleep(1000);
      }
    })();
    const inTime = (kind: string, minute: number) => job(kind, Math.min(20, Math.max(0.5, left(minute) / 60))).then(() => true, (error) => (problems.push(String(error)), false));
    const isFolded = await inTime("persons.fold_overrides", 43);
    await during;
    const folded = before - Number(await overrides());
    say(`- folded ${folded} of ${before} overrides`);
    // One run takes 200,000, also of those from the traffic.
    if (isFolded && folded < Math.min(all, 200_000) - (all - before)) problems.push("the fold left overrides behind");
    await inTime("persons.purge_deleted_events", 46);
  }

  await traffic.stop();
  const seconds = (Date.now() - start) / 1000;
  const usage = await sampler.end();
  const drained = Date.now();
  await until("the outbox is empty", 60, async () => (await outbox()).startsWith("0 ")).catch((error) => problems.push(String(error)));
  const drain = (Date.now() - drained) / 1000;
  say(`outbox empty after ${drain.toFixed(1)} s, at ${clock()}`);
  // Only those of visitors without a person: some of the others were deleted above.
  let sampleOf = "";
  const seen = async () => sampleOf = await stack.analytics(`SELECT count() = uniqExact(uuid), count() FROM events FINAL WHERE team_id = ${team.id}
    AND position(properties, '"counted":true') > 0 AND timestamp > now() - INTERVAL 2 HOUR`);
  const wanted = `1\t${traffic.counted}`;
  const storing = Date.now();
  await until(`all ${traffic.counted} events are stored`, Math.max(120, left(50)), async () => (await seen()).trim() === wanted)
    .catch((error) => problems.push(`${error}; there are: ${JSON.stringify(sampleOf)}`));
  // The others too, but a deletion takes those from before it of its persons.
  const live = await stack.analytics(`SELECT uniqExact(uuid), countIf(timestamp > fromUnixTimestamp64Milli(${afterDeletes})) FROM events FINAL
    WHERE team_id = ${team.id} AND timestamp > fromUnixTimestamp64Milli(${start - 60_000}) AND has(JSONExtractKeys(properties), 'live')`);
  say(`- stored of all ${traffic.sent} accepted events: ${live.trim().replace("\t", ", of these sent after the last deletion: ")} (accepted after it: about ${traffic.sent - sentBefore}); ${((Date.now() - storing) / 1000).toFixed(0)} s after the outbox`);
  // Each one by its id. What is only late may still come.
  const compare = async () => {
    const ids = await stack.analytics(`SELECT DISTINCT uuid FROM events FINAL WHERE team_id = ${team.id} AND timestamp > fromUnixTimestamp64Milli(${start - 60_000}) AND has(JSONExtractKeys(properties), 'live')`);
    return missing(traffic.accepted, new Set(ids.trim().split("\n")), deletedAt);
  };
  let compared = await compare();
  for (let round = 0; compared.lost.length && round < 12; round++) {
    await sleep(5000);
    compared = await compare();
  }
  say(`- by their ids: ${traffic.accepted.size} accepted, ${compared.allowed.length} missing of deleted persons from before their deletion, ${compared.lost.length} missing for no good reason; ${deletedAt.size} distinct ids were deleted`);
  if (traffic.accepted.size !== traffic.sent) problems.push(`${traffic.sent} events were accepted, but ${traffic.accepted.size} ids`);
  if (compared.lost.length) problems.push(`${compared.lost.length} accepted events are lost: ${compared.lost.slice(0, 5).join("; ")}`);
  if (!only && deletedAt.size < 1000) problems.push(`only ${deletedAt.size} distinct ids of deleted persons are known`);
  sampling = false;
  await Promise.all([watch, jobs]);
  say(`\n## Traffic\n\n- ${traffic.sent} events in ${seconds.toFixed(0)} s, ${(traffic.sent / seconds).toFixed(0)} a second, ${traffic.refused} refused`);
  say(`- outbox: at most ${mostRows} rows and ${mostLag} s behind; empty ${drain.toFixed(1)} s after the traffic`);
  for (const service of SERVICES) {
    const use = usage.services[service];
    say(`- ${service}: ${use.cpuAverage.toFixed(0)} % of a CPU, at most ${use.anonymousPeak.toFixed(0)} MB without cache, ${use.memoryPeak.toFixed(0)} MB with it`);
    if (!(await stack.running(service))) problems.push(`${service} is not running any more`);
  }
  if (usage.outOfMemoryKills > 0) problems.push(`${usage.outOfMemoryKills} processes were killed for lack of memory`);
  if (traffic.refused > 0) problems.push(`${traffic.refused} events were refused`);
  if (mostLag > 30) problems.push(`the outbox was ${mostLag} s behind`);
  if (traffic.sent / seconds < RATE * 0.97) problems.push("the traffic was slower than planned");
} catch (error) {
  problems.push(String(error));
  console.log(`processes killed for lack of memory: ${stack.outOfMemoryKills()}`);
  // Which job waits, and for what: all that comes back from a VM is the output.
  const look = (name: string, answer: Promise<string>) => answer.catch(String).then((text) => console.log(`--- ${name}\n${text.trim()}`));
  await lookAtJobs();
  await look("warnings of the app without those of slow statements", stack.logs("app", 5000).then((text) =>
    text.split("\n").filter((line) => /WARN|ERROR/.test(line) && !line.includes("slow statement")).slice(-40).map((line) => line.slice(0, 400)).join("\n")));
  for (const service of SERVICES) console.log(`--- ${service}\n${(await stack.logs(service, 40)).slice(-4000)}`);
} finally {
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
  await Stack.clean();
}
say(`\nended after ${clock()}`);
finish("persons", problems, directory);
