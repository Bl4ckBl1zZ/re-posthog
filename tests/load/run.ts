// Load on a whole stack that has 2 CPUs and 4 GB in total.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { check, generate, judge, type CheckReport, type LoadReport, type Segment } from "../../tools/test/lib/load.ts";
import { app, finish, minutes, profile as wanted, seed, standin } from "../../tools/test/lib/options.ts";
import { leaks, Sampler } from "../../tools/test/lib/sampler.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack } from "../../tools/test/lib/stack.ts";

interface Profile {
  minutes: number;
  /** Events per second over the run. */
  schedule: (seconds: number) => Segment[];
  options?: Record<string, string | number>;
  env?: Record<string, string>;
  /** Seconds until everything is visible. Recordings wait up to 30 for others. */
  settle: number;
  /** Refusing is part of the plan. */
  /** More than the server can do, until this second. It may refuse, or let requests wait. */
  overloadEnds?: (seconds: number) => number;
  warmUp?: number;
}

const flat = (seconds: number, rate: number): Segment => ({ seconds, from: rate, to: rate });

/** 15 million events in 30 days: 5.8 a second on average. A day has a quiet night, a
 * busy afternoon and short peaks up to 210 a second, as measured on the old system.
 * The run plays the 24 hours faster, at their real rates. */
function day(seconds: number): Segment[] {
  const steps = 96;
  const shape = (step: number) => 1 - 0.8 * Math.cos(((step / steps) * 24 - 3) * (Math.PI / 12));
  const list: Segment[] = [];
  const length = seconds / steps;
  for (let step = 0; step < steps; step++) {
    const [from, to] = [shape(step) * 5, shape(step + 1) * 5];
    if (step % 24 === 13) {
      const peak = Math.min(length / 3, 60);
      list.push({ seconds: length - peak, from, to }, flat(peak, 210));
    } else {
      list.push({ seconds: length, from, to });
    }
  }
  return list;
}

function bursts(seconds: number): Segment[] {
  const list: Segment[] = [];
  for (let left = seconds; left > 0; left -= 180) list.push(flat(120, 20), flat(60, 500));
  return list;
}

/** Seconds. No answer may take longer, also under overload, and that long after it all is normal again. */
const LONGEST_WAIT = 30;

const PROFILES: Record<string, Profile> = {
  // Before each merge.
  quick: { minutes: 0.75, schedule: (s) => [flat(s * 0.6, 200), flat(s * 0.4, 500)], settle: 60 },
  idle: { minutes: 10, schedule: () => [flat(1, 1)], settle: 60, warmUp: 60 },
  month: { minutes: 60, schedule: day, settle: 60 },
  bursts: { minutes: 15, schedule: bursts, settle: 60 },
  overload: {
    minutes: 3,
    // The server keeps up with 20,000 a second if the connections stay open.
    schedule: (s) => [flat(s * 0.2, 200), { seconds: s * 0.2, from: 200, to: 40_000 }, flat(s * 0.4, 40_000), flat(60, 200)],
    options: { grace: 90, "max-open": 6000, timeout: 2 * LONGEST_WAIT },
    settle: 600,
    overloadEnds: (s) => s * 0.8,
  },
};

const profile = wanted ?? "quick";
const plan = PROFILES[profile];
if (!plan) throw new Error(`unknown profile ${profile}: ${Object.keys(PROFILES).join(", ")}`);
const seconds = (minutes ?? plan.minutes) * 60;
const directory = results("load");
console.log(`load: ${profile}, ${Math.round(seconds / 6) / 10} min, seed ${seed}, results in ${directory}`);

const env = { ...app.env, ...plan.env };
const stack = await Stack.start({ ...app, env, limits: { cpus: 2, memoryMb: 4096 }, diskGb: 20 });
let load: LoadReport;
let checked: CheckReport | undefined;
let usage: Awaited<ReturnType<Sampler["end"]>>;
const problems: string[] = [];
try {
  const accounts = await seedAccounts(stack, ["load"]);
  const [team] = accounts.teams;
  await seedFlags(stack, team, LOAD_FLAGS);
  await sleep((plan.warmUp ?? 0) * 1000);
  const sampler = new Sampler(stack, directory, seconds > 3600 ? 5 : 1);
  await sampler.begin();
  const begin = Date.now();
  load = await generate(stack, team, directory, seed, plan.schedule(seconds), plan.options);
  if (profile === "idle") await sleep(Math.max(0, seconds * 1000 - (Date.now() - begin)));
  usage = await sampler.end();
  checked = await check(stack, accounts, team, directory, seed, plan.settle);
  for (const service of SERVICES) {
    writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
    if (!(await stack.running(service))) problems.push(`${service} is not running any more`);
  }
} finally {
  await Stack.clean();
}

problems.push(...judge(load, checked, plan.overloadEnds !== undefined));
const refused = Object.values(load.statuses).reduce((sum, all) => sum + (all["503"] ?? 0) + (all["429"] ?? 0), 0);
if (plan.overloadEnds) {
  // The generator leaves events out when too many requests are open.
  if (refused === 0 && load.left_out_events === 0) problems.push("no request was refused or had to wait long, so the overload was not one: raise the rate");
  const slowest = Math.max(...load.sent.map(([, ms]) => ms));
  if (slowest > LONGEST_WAIT * 1000) problems.push(`a request waited ${(slowest / 1000).toFixed(1)} s, the limit is ${LONGEST_WAIT} s`);
  const after = load.sent.slice(Math.ceil(plan.overloadEnds(seconds)) + LONGEST_WAIT);
  const sum = (index: number) => after.reduce((all, second) => all + second[index], 0);
  const late = Math.max(...after.map(([, ms]) => ms));
  if (sum(0) < 100) problems.push(`only ${sum(0)} requests were sent after the overload, too few to see if the server works normally again`);
  if (sum(2) > 0 || late > 2000) problems.push(`${LONGEST_WAIT} s after the overload ${sum(2)} of ${sum(0)} requests had no answer 200, and the slowest took ${(late / 1000).toFixed(1)} s`);
} else if (refused > 0) problems.push(`${refused} requests were refused at a load that must fit`);
if (load.flags_checked === 0 && profile !== "idle") problems.push("no flag was checked");
if (usage.outOfMemoryKills > 0) problems.push(`${usage.outOfMemoryKills} processes were killed for lack of memory`);
const { growth } = usage;
// An overload has no steady state to compare. Its peak has a limit below.
if (leaks(growth) && !plan.overloadEnds) {
  problems.push(`the app's memory grows steadily: ${growth.mb.toFixed(0)} MB in half the run, ${growth.mbPerHour.toFixed(0)} MB per hour`);
}
// The product's budgets, docs/architecture.md.
if (usage.services.app.anonymousPeak > (profile === "idle" ? 200 : 1024)) {
  problems.push(`the app used ${usage.services.app.anonymousPeak.toFixed(0)} MB`);
}
if (profile === "idle" && usage.totalAnonymousPeak > 2048) {
  problems.push(`the idle stack used ${usage.totalAnonymousPeak.toFixed(0)} MB, the budget is 2048`);
}

const round = (value: number, digits = 1) => value.toFixed(digits);
const lines = [
  `# Load: ${profile}`,
  "",
  `${new Date().toISOString()}, ${standin ? "stand-in" : "product"}, seed ${seed}, ${round(seconds / 60)} min, limit 2 CPUs and 4 GB in total.`,
  "",
  problems.length ? "**Failed**" : "**Passed**",
  ...problems.map((problem) => `- ${problem}`),
  "",
  "| | CPU avg % | CPU p95 % | RAM start MB | RAM end MB | RAM peak MB | with cache MB | written MB | disk before MB | disk after MB |",
  "|---|---|---|---|---|---|---|---|---|---|",
  ...SERVICES.map((service) => {
    const s = usage.services[service];
    const cells = [s.cpuAverage, s.cpuP95, s.anonymousStart, s.anonymousEnd, s.anonymousPeak, s.memoryPeak, s.writtenMb, s.diskStartMb, s.diskEndMb];
    return `| ${service} | ${cells.map((cell) => round(cell)).join(" | ")} |`;
  }),
  `| all | ${round(usage.totalCpuAverage)} | ${round(usage.totalCpuP95)} | | | ${round(usage.totalAnonymousPeak)} | | | | |`,
  "",
  "100 % is one CPU. RAM is without page cache.",
  `Waiting for CPU ${usage.pressureP95.cpu} %, memory ${usage.pressureP95.memory} %, disk ${usage.pressureP95.io} % of the time (p95).`,
  `Memory growth of the app: ${round(growth.mb)} MB from the 2nd to the 4th quarter, ${growth.steady ? "steady" : "not steady"}.`,
  "",
  "| Events | |",
  "|---|---|",
  `| offered | ${load.offered_events} |`,
  `| acknowledged | ${load.acknowledged_events} |`,
  `| given up without an answer 200 | ${load.open_events} |`,
  `| visible | ${checked?.events.visible ?? "not checked"} |`,
  `| missing / doubled / unknown | ${checked ? `${checked.events.missing_count} / ${checked.events.doubled_count} / ${checked.events.foreign_count}` : "not checked"} |`,
  `| seconds until all were visible | ${checked ? round(checked.seconds_until_visible) : "not checked"} |`,
  `| recording uploads acknowledged / visible | ${load.acknowledged_replays} / ${checked?.replays.visible ?? "not checked"} |`,
  `| events compared in full / merged pairs of persons / differences | ${checked ? `${checked.compared} / ${load.acknowledged_pairs} / ${checked.wrong_count}` : "not checked"} |`,
  `| flags compared | ${load.flags_checked} |`,
  "",
  "| Path | answers | p50 ms | p95 ms | p99 ms | max ms |",
  "|---|---|---|---|---|---|",
  ...Object.entries(load.statuses).map(([path, statuses]) => {
    const latency = load.latency_of_200[path];
    const answers = Object.entries(statuses).map(([status, count]) => `${status === "0" ? "none" : status}: ${count}`).join(", ");
    const cells = latency ? [latency.p50_ms, latency.p95_ms, latency.p99_ms, latency.max_ms].map((ms) => round(ms)) : ["", "", "", ""];
    return `| ${path} | ${answers} | ${cells.join(" | ")} |`;
  }),
  "",
  ...Object.entries(Object.groupBy(load.unanswered, ([, , , why]) => why)).map(([why, all = []]) =>
    `Without an answer: ${all.length} times "${why}", from ${round(Math.min(...all.map(([ms]) => ms)) / 1000)} to ${round(Math.max(...all.map(([ms]) => ms)) / 1000)} s.`),
  `Generator: ${round(load.generator.cpu_percent_of_one_core)} % of one CPU, ${round(load.generator.cpu_ms_per_1000_events)} ms CPU per 1,000 events, ${round(load.generator.peak_memory_mb)} MB. It runs outside the limits.`,
  "",
];
writeFileSync(join(directory, "report.md"), lines.join("\n"));
writeFileSync(join(directory, "report.json"), JSON.stringify({ profile, seed, problems, usage, load, checked }, null, 1));
console.log(lines.join("\n"));
finish(`load ${profile}`, problems, directory);
