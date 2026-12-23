// The budgets of docs/architecture.md on one stack with 2 CPUs and 4 GB in all: idle,
// the average load of 15 million events a month, and bursts, while somebody uses the
// queries. `--minutes N` sets the length of the long parts, 10 by default. `--events 15`
// makes a project with 15 million events first, and the queries are about that one.
// `--only idle,average` and `--only "burst,idle after the load"` are two halves for two VMs.
// `--cpus 0.8` gives the stack less time on the 2 CPUs, as if they were slower.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { Api } from "../../tools/test/lib/api.ts";
import { check, generate, judge, type CheckReport, type LoadReport } from "../../tools/test/lib/load.ts";
import { app, cpuLimit, finish, gate, millions, minutes as given, only, seed } from "../../tools/test/lib/options.ts";
import { Sampler } from "../../tools/test/lib/sampler.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags, type Accounts, type Team } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack } from "../../tools/test/lib/stack.ts";
import { seedLarge } from "../persons/seed.ts";

const minutes = given ?? 10;
/** 15 million in 30 days. */
const AVERAGE = 15e6 / (30 * 86_400);
const BURST = 500;
const LIMITS = { cpus: cpuLimit, memoryMb: 4096 };
/** Seconds until all events of a part must be visible. */
const SETTLE = 60;

const last = { dateRange: { date_from: "-7d" } };
const node = (event: string, more = {}) => ({ kind: "EventsNode", event, ...more });
const QUERIES: Record<string, object> = {
  "trend by hour": { kind: "TrendsQuery", ...last, interval: "hour", series: [node("$pageview"), node("order completed")] },
  "trend with a breakdown": { kind: "TrendsQuery", ...last, series: [node("$pageview", { math: "dau" })], breakdownFilter: { breakdown: "$pathname", breakdown_type: "event" } },
  funnel: { kind: "FunnelsQuery", ...last, series: [node("$pageview"), node("$autocapture"), node("item added")] },
  retention: { kind: "RetentionQuery", ...last, retentionFilter: { period: "Day", totalIntervals: 7 } },
  "SQL over all events": { kind: "HogQLQuery", query: "SELECT event, count(), uniq(person_id) FROM events GROUP BY event ORDER BY count() DESC" },
  "newest events": { kind: "HogQLQuery", query: "SELECT event, distinct_id, properties FROM events ORDER BY timestamp DESC LIMIT 100" },
};

const quantile = (values: number[], share: number) =>
  [...values].sort((a, b) => a - b)[Math.min(values.length - 1, Math.floor(values.length * share))] ?? NaN;
const round = (value: number, digits = 1) => value.toFixed(digits);

interface Part {
  name: string;
  usage: Awaited<ReturnType<Sampler["end"]>>;
  load?: LoadReport;
  checked?: CheckReport;
  /** Milliseconds by query. */
  queries: Map<string, number[]>;
  /** Age in seconds of the newest event that queries show, once a second. */
  ages: number[];
}

const directory = results("budget");
const problems: string[] = [];
const NAMES = ["idle", "average", "burst", "idle after the load"];
const unknown = only?.split(",").find((name) => !NAMES.includes(name));
if (unknown !== undefined) throw new Error(`there is no part "${unknown}", only ${NAMES.join(", ")}`);
const parts: Part[] = [];
console.log(`budget: ${minutes} min for each part, seed ${seed}, results in ${directory}`);
const stack = await Stack.start({ ...app, gate, limits: millions ? undefined : LIMITS, diskGb: 30 });

async function part(name: string, length: number, rate?: number, accounts?: Accounts, team?: Team, asked = team) {
  if (only && !only.split(",").includes(name)) return;
  const own = join(directory, name.replaceAll(" ", "-"));
  mkdirSync(own);
  const sampler = new Sampler(stack, own);
  const [queries, ages] = [new Map<string, number[]>(), [] as number[]];
  let load: LoadReport | undefined;
  let checked: CheckReport | undefined;
  await sampler.begin();
  if (!rate || !accounts || !team || !asked) await sleep(length * 1000);
  else {
    const api = new Api(stack.directUrl, accounts);
    let isRunning = true;
    // Somebody who opens one after the other, always without the cache.
    const reader = (async () => {
      while (isRunning) {
        for (const [what, query] of Object.entries(QUERIES)) {
          const begin = performance.now();
          try {
            await api.run(asked, query);
            queries.set(what, [...(queries.get(what) ?? []), performance.now() - begin]);
          } catch (error) {
            problems.push(`${name}: ${what}: ${error}`);
          }
          await sleep(2000);
          if (!isRunning) return;
        }
      }
    })();
    const watcher = (async () => {
      // The first events need their time to arrive.
      await sleep(10_000);
      while (isRunning) {
        const [[newest] = []] = await api
          .query(team, "SELECT toUnixTimestamp64Milli(max(timestamp)) FROM events WHERE timestamp > now() - INTERVAL 1 HOUR")
          .catch((error) => (problems.push(`${name}: age: ${error}`), []));
        if (Number(newest) > 0) ages.push((Date.now() - Number(newest)) / 1000);
        await sleep(rate > 50 ? 1000 : 5000);
      }
    })();
    load = await generate(stack, team, own, seed, [{ seconds: length, from: rate, to: rate }]);
    isRunning = false;
    // At once, since its time until all is visible is the lag after the load.
    [checked] = await Promise.all([check(stack, accounts, team, own, seed, SETTLE), reader, watcher]);
    problems.push(...judge(load, checked).map((problem) => `${name}: ${problem}`));
    const refused = Object.values(load.statuses).reduce((sum, all) => sum + (all["503"] ?? 0) + (all["429"] ?? 0), 0);
    if (refused) problems.push(`${name}: ${refused} requests were refused at a load that must fit`);
  }
  const usage = await sampler.end();
  if (usage.outOfMemoryKills) problems.push(`${name}: ${usage.outOfMemoryKills} processes were killed for lack of memory`);
  parts.push({ name, usage, load, checked, queries, ages });
  // At once: a machine that goes away in the middle takes the report with it.
  const { services, ...all } = usage;
  console.log(`part: ${JSON.stringify({ name, all, services, latency: load?.latency_of_200, visibleAfter: checked?.seconds_until_visible,
    ages: ages.length ? [0.5, 0.95, 1].map((share) => quantile(ages, share)) : undefined,
    queries: Object.fromEntries([...queries].map(([what, times]) => [what, [quantile(times, 0.5), Math.max(...times)].map(Math.round)])), problems })}`);
}

try {
  const accounts = await seedAccounts(stack, ["large", "average", "burst"]);
  const [large, average, burst] = accounts.teams;
  for (const team of accounts.teams) await seedFlags(stack, team, LOAD_FLAGS);
  if (millions) {
    const begin = Date.now();
    const persons = Math.round(millions * 20_000);
    await seedLarge(stack, accounts, { persons, groups: 10_000, events: millions * 1e6, overrides: Math.round(persons / 4) });
    // From here on like the server that it is for, with empty caches.
    await stack.limit(LIMITS);
    for (const service of ["app", "postgres", "clickhouse"] as const) await stack.kill(service);
    for (const service of ["postgres", "clickhouse", "app"] as const) {
      await stack.startService(service);
      await stack.ready(service, 300);
    }
    console.log(`filled after ${Math.round((Date.now() - begin) / 1000)} s`);
  }
  await sleep(60_000);
  await part("idle", minutes * 60);
  await part("average", minutes * 30, AVERAGE, accounts, average, millions ? large : average);
  await part("burst", minutes * 60, BURST, accounts, burst, millions ? large : burst);
  // Merges go on for a while.
  await sleep(60_000);
  await part("idle after the load", minutes * 20);
  for (const service of SERVICES) {
    writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
    if (!(await stack.running(service))) problems.push(`${service} is not running any more`);
  }
} finally {
  await Stack.clean();
}

for (const { name, usage } of parts) {
  if (!name.startsWith("idle")) continue;
  const [all, own] = [usage.totalAnonymousPeak, usage.services.app.anonymousPeak];
  if (all > 2048) problems.push(`${name}: the stack used ${round(all, 0)} MB, the budget is 2048`);
  if (own > 200) problems.push(`${name}: the app used ${round(own, 0)} MB, the budget is 200`);
}

const loaded = parts.filter((part) => part.load);
const model = readFileSync("/proc/cpuinfo", "utf8").match(/^model name\s*: (.*)$/m)?.[1] ?? "unknown";
const lines = [
  "# Budgets",
  "",
  `${new Date().toISOString()}, seed ${seed}, ${minutes} min idle and of bursts, half of it average load. The stack is limited to ${cpuLimit === 2 ? "2 CPUs" : `the time of ${cpuLimit} CPUs on 2`} and 4 GB in all. ${millions ? `It held ${millions} million events before, and the queries are about them.` : "It was empty before."}`,
  `Machine: ${model}, ${cpus().length} CPUs${cpus().length > 2 ? "" : ", which the load generator and the checks share with the stack"}.`,
  "",
  problems.length ? "**Failed**" : "**Passed**",
  ...problems.slice(0, 30).map((problem) => `- ${problem}`),
  "",
  "Memory in MB, without page cache; in brackets the highest with page cache, which the kernel takes back when it is needed. 100 % is one CPU.",
  "",
  "| Part | ClickHouse | Postgres | App | " + (gate ? "Gate | " : "") + "All, highest at one time | CPU of all, average | p95 |",
  "|---|---|---|---|---|---|---|" + (gate ? "---|" : ""),
  ...parts.map(({ name, usage }) => {
    const memory = (["clickhouse", "postgres", "app", ...(gate ? ["gate" as const] : [])] as const).map((service) => {
      const { anonymousPeak, memoryPeak } = usage.services[service];
      return `${round(anonymousPeak, 0)} (${round(memoryPeak, 0)})`;
    });
    return `| ${name} | ${memory.join(" | ")} | ${round(usage.totalAnonymousPeak, 0)} | ${round(usage.totalCpuAverage)} % | ${round(usage.totalCpuP95)} % |`;
  }),
  "",
  "| CPU, average | ClickHouse | Postgres | App |" + (gate ? " Gate |" : ""),
  "|---|---|---|---|" + (gate ? "---|" : ""),
  ...parts.map(({ name, usage: { services: s } }) => `| ${name} | ${round(s.clickhouse.cpuAverage)} % | ${round(s.postgres.cpuAverage)} % | ${round(s.app.cpuAverage)} % |${gate ? ` ${round(s.gate.cpuAverage)} % |` : ""}`),
  "",
  "| Events | Offered | Acknowledged | Visible | Missing / doubled / unknown | Seconds after the load until all events and recordings were visible | Age of the newest visible event, median / p95 / highest | Longest waits for CPU |",
  "|---|---|---|---|---|---|---|---|",
  ...loaded.map(({ name, load, checked, ages, usage }) => {
    const events = checked?.events;
    const found = events ? `${events.missing_count} / ${events.doubled_count} / ${events.foreign_count}` : "not checked";
    return `| ${name} | ${load?.offered_events} | ${load?.acknowledged_events} | ${events?.visible ?? "not checked"} | ${found} | ${checked ? round(checked.seconds_until_visible) : "not checked"} | ${[0.5, 0.95, 1].map((share) => round(quantile(ages, share))).join(" / ")} s | ${usage.pressureP95.cpu} % |`;
  }),
  "",
  "| Answers in ms, p50 / p95 / p99 | " + loaded.map(({ name }) => name).join(" | ") + " |",
  "|---|" + loaded.map(() => "---|").join(""),
  ...Object.keys(loaded[0]?.load?.latency_of_200 ?? {}).map((path) => `| ${path} | ${loaded.map(({ load }) => {
    const found = load?.latency_of_200[path];
    return found ? [found.p50_ms, found.p95_ms, found.p99_ms].map((ms) => round(ms)).join(" / ") : "";
  }).join(" | ")} |`),
  "",
  "| Queries in ms, p50 / highest | " + loaded.map(({ name }) => name).join(" | ") + " |",
  "|---|" + loaded.map(() => "---|").join(""),
  ...Object.keys(QUERIES).map((what) => `| ${what} | ${loaded.map(({ queries }) => {
    const times = queries.get(what) ?? [];
    return times.length ? `${round(quantile(times, 0.5), 0)} / ${round(Math.max(...times), 0)}` : "none";
  }).join(" | ")} |`),
  "",
];
writeFileSync(join(directory, "report.md"), lines.join("\n"));
writeFileSync(join(directory, "report.json"), JSON.stringify({ seed, model, problems, parts: parts.map((part) => ({ ...part, queries: Object.fromEntries(part.queries) })) }, null, 1));
console.log(lines.join("\n"));
finish("budget", problems, directory);
