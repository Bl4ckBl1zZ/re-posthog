// What expensive queries do to everything else, on one stack with 2 CPUs and 4 GB in all:
// 500 events per second, and flags, while somebody has no, 1, 5 and 20 queries open that
// read all properties, and then 20 that together want far more memory than there is.
// `--events 15` (the default) are the millions of events that are there before, `--minutes`
// the length of each part (1), and `--cpus 0.8` gives the stack less time.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { check, generate, judge } from "../../tools/test/lib/load.ts";
import { app, cpuLimit, finish, millions as given, minutes as length, seed } from "../../tools/test/lib/options.ts";
import { Sampler } from "../../tools/test/lib/sampler.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags, type Accounts, type Team } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack } from "../../tools/test/lib/stack.ts";
import { seedLarge } from "../persons/seed.ts";

const millions = given || 15;
const LIMITS = { cpus: cpuLimit, memoryMb: 4096 };
const RATE = 500;
const minutes = length ?? 1;

// The number makes each one another query, so that none has the answer of another.
const all = (n: number) => `SELECT max(length(replaceAll(toString(properties), 'a${n}', 'b'))) FROM events`;
const large = (n: number) => `SELECT length(groupUniqArray(concat(toString(uuid), 'a${n}'))) FROM events`;
const PARTS: [name: string, open: number, query: (n: number) => string][] = [
  ["no query", 0, all],
  ["1 query", 1, all],
  ["5 queries", 5, all],
  ["20 queries", 20, all],
  ["20 for all memory", 20, large],
];

const directory = results("queries");
const problems: string[] = [];
const lines: string[] = [];
const stack = await Stack.start({ ...app, diskGb: 30 });
const clickhouseStart = async () => Number(await stack.clickhouse("SELECT toUnixTimestamp(now()) - uptime()"));

/** Keeps this many queries open until `signal`, and counts the answers by their text. */
async function ask(accounts: Accounts, team: Team, open: number, query: (n: number) => string, signal: AbortSignal) {
  const answers = new Map<string, number>();
  let next = 0;
  const one = async () => {
    while (!signal.aborted) {
      let answer: string;
      try {
        const response = await fetch(`${stack.directUrl}/api/environments/${team.id}/query/`, {
          method: "POST",
          headers: { authorization: `Bearer ${accounts.apiKey}`, "content-type": "application/json" },
          body: JSON.stringify({ query: { kind: "HogQLQuery", query: query(next++) }, refresh: "force_blocking" }),
          signal,
        });
        const body = (await response.json()) as { detail?: string };
        answer = response.ok ? "answered" : `${response.status} ${body.detail}`;
      } catch (error) {
        if (signal.aborted) return;
        answer = `no answer: ${error}`;
      }
      answers.set(answer, (answers.get(answer) ?? 0) + 1);
    }
  };
  await Promise.all(Array.from({ length: open }, one));
  return answers;
}

try {
  const accounts = await seedAccounts(stack, ["large", ...PARTS.map(([name]) => name)]);
  const [big, ...teams] = accounts.teams;
  for (const team of accounts.teams) await seedFlags(stack, team, LOAD_FLAGS);
  const persons = Math.round(millions * 20_000);
  await seedLarge(stack, accounts, { persons, groups: 10_000, events: millions * 1e6, overrides: Math.round(persons / 4) });
  await stack.limit(LIMITS);
  for (const service of ["app", "postgres", "clickhouse"] as const) await stack.kill(service);
  for (const service of ["postgres", "clickhouse", "app"] as const) {
    await stack.startService(service);
    await stack.ready(service, 300);
  }
  await sleep(30_000);
  const started = await clickhouseStart();
  for (const [index, [name, open, query]] of PARTS.entries()) {
    const [team, own] = [teams[index], join(directory, name.replaceAll(" ", "-"))];
    mkdirSync(own);
    const sampler = new Sampler(stack, own);
    await sampler.begin();
    const leave = new AbortController();
    const asked = ask(accounts, big, open, query, leave.signal);
    const load = await generate(stack, team, own, seed, [{ seconds: minutes * 60, from: RATE, to: RATE }]);
    leave.abort();
    const answers = await asked;
    const checked = await check(stack, accounts, team, own, seed, 60);
    const usage = await sampler.end();
    problems.push(...judge(load, checked).map((problem) => `${name}: ${problem}`));
    if (usage.outOfMemoryKills) problems.push(`${name}: ${usage.outOfMemoryKills} processes were killed for lack of memory`);
    if (Math.abs((await clickhouseStart()) - started) > 3) problems.push(`${name}: ClickHouse ended and began again`);
    for (const answer of answers.keys()) {
      if (!/^answered$|too much memory|too long/.test(answer)) problems.push(`${name}: a query got: ${answer}`);
    }
    const { clickhouse, app: own_app } = usage.services;
    lines.push(
      `${name}: ${load.acknowledged_events} of ${load.offered_events} events, all visible ${checked?.seconds_until_visible.toFixed(1)} s after the end`,
      ...Object.entries(load.latency_of_200).map(([path, at]) => `  ${path}: p50 ${at.p50_ms} p95 ${at.p95_ms} p99 ${at.p99_ms} most ${at.max_ms} ms`),
      ...[...answers].map(([answer, count]) => `  ${count} x ${answer}`),
      `  CPU ClickHouse ${clickhouse.cpuAverage.toFixed(0)} %, app ${own_app.cpuAverage.toFixed(0)} %; memory without page cache at most ${clickhouse.anonymousPeak.toFixed(0)} and ${own_app.anonymousPeak.toFixed(0)} MB`,
    );
    // At once: a machine that goes away in the middle takes the report with it.
    console.log(lines.slice(lines.findLastIndex((line) => line.startsWith(name))).join("\n"));
  }
  for (const service of SERVICES) {
    if (!(await stack.running(service))) problems.push(`${service} is not running any more`);
  }
} catch (error) {
  // Why a service ended is gone with its container.
  console.log(await stack.state());
  throw error;
} finally {
  await Stack.clean();
}
writeFileSync(join(directory, "report.txt"), lines.join("\n"));
finish("queries", problems, directory);
