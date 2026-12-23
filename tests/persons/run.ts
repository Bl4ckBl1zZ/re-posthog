// How long people wait on the pages of persons and groups in a large project, and if the
// jobs and the outbox keep up, while events with $identify arrive.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { app, finish, millions, only, quick } from "../../tools/test/lib/options.ts";
import { Sampler } from "../../tools/test/lib/sampler.ts";
import { seedAccounts, seedFlags, LOAD_FLAGS } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack, until } from "../../tools/test/lib/stack.ts";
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
const clock = () => `${((Date.now() - began) / 1000).toFixed(0)} s`;

const stack = await Stack.start({ ...app, diskGb: 30 });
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

  const measured: Record<string, { times: number[]; note: string }> = {};
  /** `check` says what is wrong with an answer. */
  const measure = async (name: string, times: number, make: (round: number) => Promise<Answer>, check?: (body: any) => string | undefined) => {
    // `--only group:` measures just the pages with that in their name.
    if (only && !name.includes(only)) return;
    const entry = (measured[name] = { times: [] as number[], note: "" });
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
    say(`| ${name} | ${median.toFixed(0)} | ${most.toFixed(0)} | ${entry.note} |`);
    if (entry.note) problems.push(`${name}: ${entry.note}`);
    if (most > MOST_MS) problems.push(`${name} took ${most.toFixed(0)} ms`);
  };
  const some = (round: number) => 2 * Math.floor(((round * 7919 + 13) % 9973) / 9973 * (SIZE.persons / 2 - 200) + 100);
  const uuidOf = async (n: number) => (await stack.sql(`SELECT ${personUuid.replace("n)", `${n})`)};`)).trim();
  const count = (wanted: number) => (body: any) =>
    body.results.length === wanted ? undefined : `${body.results.length} rows, not ${wanted}`;
  const some_rows = (body: any) => (body.results.length > 0 ? undefined : "no rows");
  const filter = (key: string, value: unknown, operator = "exact") =>
    `properties=${encodeURIComponent(JSON.stringify([{ type: "person", key, value, operator }]))}`;
  const run = (query: object) => call("POST", queries, { query, refresh: "force_blocking" });

  const pages = async (rounds: number) => {
    say("| | median ms | most ms | |\n|---|---|---|---|");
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
      orderBy: ["timestamp DESC"], after: "-30d", limit: 100, personId: uuids[n] }), some_rows);
    await measure("person: events of all time", rounds, (n) => run({ kind: "EventsQuery", select: ["uuid", "event", "timestamp"],
      orderBy: ["timestamp DESC"], after: "all", limit: 100, personId: uuids[n] }), some_rows);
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
  const sampler = new Sampler(stack, directory, 1);
  await sampler.begin();
  const traffic = new Traffic(stack.directUrl, team, SIZE.persons);
  traffic.start(RATE);
  const start = Date.now();
  await sleep(10_000);
  say(`\n## Pages, with ${RATE} events a second\n`);
  await pages(8);

  if (!only) {
    say("\n## Changes\n\n| | median ms | most ms | |\n|---|---|---|---|");
    const targets = await Promise.all(Array.from({ length: 40 }, (_, n) => uuidOf(some(n + 100))));
    await measure("set a property", 8, (n) => call("POST", `/persons/${targets[n]}/update_property/`, { key: "note", value: n }));
    await measure("merge", 8, (n) => call("POST", `/persons/${targets[n]}/merge/`, { ids: [targets[n + 8]] }),
      (body) => (body.distinct_ids.length >= 4 ? undefined : `${body.distinct_ids.length} ids`));
    await measure("split", 8, (n) => call("POST", `/persons/${targets[n]}/split/`, { distinct_ids_to_split: [`user-${some(n + 108)}`] }));
    await measure("delete with events", 8, (n) => call("DELETE", `/persons/${targets[n + 16]}/?delete_events=true`));
    await measure("delete 1,000 with events", 2, (n) => call("POST", "/persons/bulk_delete/", {
      distinct_ids: Array.from({ length: 1000 }, (_, index) => `user-${some(n * 1000 + index + 500)}`), delete_events: true }));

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
    const deleting = Date.now();
    await done("persons.delete_events", 10);
    say(`- events of ${2016} deleted persons: ${((Date.now() - deleting) / 1000).toFixed(0)} s after the last request`);
    const left = await stack.analytics(`SELECT count() FROM events WHERE team_id = ${team.id} AND distinct_id = 'user-${some(500)}' AND NOT has(JSONExtractKeys(properties), 'live')`);
    if (left.trim() !== "0") problems.push(`${left.trim()} events of a deleted person are left`);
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
    await job("persons.fold_overrides", 20);
    await during;
    const folded = before - Number(await overrides());
    say(`- folded ${folded} of ${before} overrides`);
    // One run takes 200,000, also of those from the traffic.
    if (folded < Math.min(all, 200_000) - (all - before)) problems.push("the fold left overrides behind");
    await job("persons.purge_deleted_events", 20);
  }

  await traffic.stop();
  const seconds = (Date.now() - start) / 1000;
  const usage = await sampler.end();
  const drained = Date.now();
  await until("the outbox is empty", 60, async () => (await outbox()).startsWith("0 "));
  const drain = (Date.now() - drained) / 1000;
  sampling = false;
  await watch;
  // Only those of visitors without a person: some of the others were deleted above.
  const seen = async () => stack.analytics(`SELECT count() = uniqExact(uuid), count() FROM events FINAL WHERE team_id = ${team.id}
    AND position(properties, '"counted":true') > 0 AND timestamp > now() - INTERVAL 2 HOUR`);
  const wanted = `1\t${traffic.counted}`;
  await until(`all ${traffic.counted} events are stored`, 120, async () => (await seen()).trim() === wanted);
  say(`\n## Traffic\n\n- ${traffic.sent} events in ${seconds.toFixed(0)} s, ${(traffic.sent / seconds).toFixed(0)} a second, ${traffic.refused} refused; all stored`);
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
  for (const service of SERVICES) console.log(`--- ${service}\n${(await stack.logs(service, 40)).slice(-4000)}`);
} finally {
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
  await Stack.clean();
}
say(`\nended after ${clock()}`);
finish("persons", problems, directory);
