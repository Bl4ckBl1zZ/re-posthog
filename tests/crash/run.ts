// Kills, power cuts, a full disk and long outages under load. Afterwards every
// acknowledged event must be visible exactly once.
//
// The seed fixes the order, the kinds and the waiting times. What the server is
// doing at the moment of a kill still differs from run to run.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { check, generate, judge, type LoadReport } from "../../tools/test/lib/load.ts";
import { app, finish, minutes, only, quick, seed } from "../../tools/test/lib/options.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack, type Service } from "../../tools/test/lib/stack.ts";

/** Repeatable random numbers: mulberry32. */
let state = seed;
const random = () => {
  state = (state + 0x6d2b79f5) | 0;
  let t = Math.imul(state ^ (state >>> 15), 1 | state);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
};
const between = (low: number, high: number) => low + random() * (high - low);

interface Note {
  /** Seconds since the start of the load. */
  from: number;
  to: number;
  what: string;
  /** The app was up and had disk space, so it must have gone on accepting. */
  mustAccept: boolean;
}

const directory = results("crash");
const duration = (minutes ?? (quick ? 1.25 : 20)) * 60;
const outage = quick ? 8 : Math.min(300, duration / 4);
const problems: string[] = [];
const notes: Note[] = [];
const stack = await Stack.start({ ...app, diskGb: quick ? 3 : 6 });
let begin = Date.now();
const now = () => (Date.now() - begin) / 1000;

async function during(what: string, mustAccept: boolean, work: () => Promise<unknown>) {
  const from = now();
  console.log(`${from.toFixed(1).padStart(7)} s  ${what}`);
  await work();
  notes.push({ from, to: now(), what, mustAccept });
}

/** Starts what is down, and waits until all three work. */
async function recover() {
  for (const service of SERVICES) {
    if (!(await stack.running(service))) await stack.startService(service);
  }
  for (const service of SERVICES) await stack.ready(service, 90);
}

const kill = (...services: Service[]) => async () => {
  const apart = between(0, 0.3);
  const others = services.filter((service) => service !== "app");
  await during(`kill ${services.join(", ")}`, !services.includes("app"), async () => {
    // Not quite at the same time: which one is first makes a difference.
    await Promise.all([
      ...(services.includes("app") ? [stack.kill("app")] : []),
      ...others.map(async (service) => (await sleep(apart * 1000), stack.kill(service))),
    ]);
    await sleep(between(0, 2500));
  });
  await recover();
};

const ACTIONS: Record<string, () => Promise<void>> = {
  "kill-app": kill("app"),
  "kill-clickhouse": kill("clickhouse"),
  "kill-postgres": kill("postgres"),
  "kill-app-clickhouse": kill("app", "clickhouse"),
  "kill-app-postgres": kill("app", "postgres"),
  "kill-all": kill("app", "clickhouse", "postgres"),
  "kill-while-recovering": async () => {
    await during("kill app, and again while it starts", false, async () => {
      for (let time = 0; time < 3; time++) {
        await stack.kill("app").catch(() => "");
        await stack.startService("app");
        await sleep(between(5, 400));
      }
      await stack.kill("app").catch(() => "");
    });
    await recover();
  },
  "power-cut": async () => {
    await during("power cut", false, () => stack.cutPower());
    await recover();
  },
  "disk-full": async () => {
    await during("disk full", false, async () => {
      await stack.fillDisk();
      await sleep(between(3, quick ? 6 : 60) * 1000);
      await stack.freeDisk();
    });
    await recover();
  },
  "clickhouse-hangs": async () => {
    await stack.pause("clickhouse");
    await during("ClickHouse hangs", true, () => sleep(outage * between(0.6, 1) * 1000));
    await stack.resume("clickhouse");
    await recover();
  },
  "clickhouse-away": async () => {
    await stack.kill("clickhouse");
    await during("ClickHouse is away", true, () => sleep(outage * between(0.6, 1) * 1000));
    await recover();
  },
};

/** Every kind once in random order, then again. */
function* plan(): Generator<string> {
  const names = only ? only.split(",") : Object.keys(ACTIONS);
  const unknown = names.find((name) => !ACTIONS[name]);
  if (unknown) throw new Error(`unknown action ${unknown}: ${Object.keys(ACTIONS).join(", ")}`);
  for (;;) {
    const left = [...names];
    while (left.length) yield left.splice(Math.floor(random() * left.length), 1)[0];
  }
}

console.log(`crash: ${duration / 60} min, seed ${seed}, results in ${directory}`);
let load: LoadReport;
let checked: Awaited<ReturnType<typeof check>>;
const done: string[] = [];
try {
  const accounts = await seedAccounts(stack, ["crash"]);
  const [team] = accounts.teams;
  await seedFlags(stack, team, LOAD_FLAGS);
  await stack.settle();
  begin = Date.now();
  // Longer than SDKs try, so that the run shows what the server does with everything.
  const options = { attempts: 100_000, "max-delay-ms": 2000, grace: 90, resend: 0.02 };
  const loading = generate(stack, team, directory, seed, [{ seconds: duration, from: 150, to: 150 }], options);
  loading.catch(() => {});
  await sleep(3000);
  try {
    for (const name of plan()) {
      // In a quick run every kind comes once, also if that takes a little longer.
      const once = done.length < (only ? only.split(",").length : Object.keys(ACTIONS).length);
      if (now() > duration - 5 && !(quick && once)) break;
      if (quick && !once) break;
      await ACTIONS[name]();
      done.push(name);
      await sleep(between(500, quick ? 2500 : 15_000));
    }
  } catch (error) {
    problems.push(`after ${notes.at(-1)?.what}: ${error instanceof Error ? error.message : error}`);
  }
  load = await loading;
  if (problems.length === 0) checked = await check(stack, accounts, team, directory, seed, quick ? 60 : 600);
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 5000));
} finally {
  await Stack.clean();
}

problems.push(...judge(load, checked));
for (const note of notes.filter((note) => note.mustAccept)) {
  // Whole seconds inside the outage, without its edges.
  const inside = load.timeline.slice(Math.ceil(note.from) + 1, Math.floor(note.to));
  const accepted = inside.reduce((sum, second) => sum + second[0], 0);
  if (inside.length > 0 && accepted === 0) problems.push(`no event was accepted during "${note.what}" at ${note.from.toFixed(0)} s`);
}
const lines = [
  "# Crashes",
  "",
  `${new Date().toISOString()}, seed ${seed}, ${duration / 60} min, ${done.length} disturbances.`,
  "",
  problems.length ? "**Failed**" : "**Passed**",
  ...problems.map((problem) => `- ${problem}`),
  "",
  `Offered ${load.offered_events} events, acknowledged ${load.acknowledged_events}, open ${load.open_events}.`,
  checked
    ? `Visible ${checked.events.visible}, missing ${checked.events.missing_count}, doubled ${checked.events.doubled_count}. ` +
      `${checked.events.stored_without_acknowledgement} more were stored without an answer.`
    : "Not checked.",
  "",
  "| From s | To s | What |",
  "|---|---|---|",
  ...notes.map((note) => `| ${note.from.toFixed(1)} | ${note.to.toFixed(1)} | ${note.what} |`),
  "",
];
writeFileSync(join(directory, "report.md"), lines.join("\n"));
writeFileSync(join(directory, "report.json"), JSON.stringify({ seed, problems, notes, load, checked }, null, 1));
console.log(lines.slice(4).join("\n"));
finish("crash", problems, directory);
