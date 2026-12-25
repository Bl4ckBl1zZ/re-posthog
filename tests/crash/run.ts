// Kills, power cuts, full disks, slow and absent databases, updates cut off half way and
// a clock that jumps, all under load. Afterwards every acknowledged event must be
// visible exactly once, with its content.
//
// The seed fixes the order, the kinds and the waiting times. What the server is
// doing at the moment of a kill still differs from run to run.
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { open } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { check, generate, judge, type LoadReport } from "../../tools/test/lib/load.ts";
import { app, finish, gate, minutes, only, outage as asked, quick, seed, standin } from "../../tools/test/lib/options.ts";
import { part, share } from "../../tools/test/lib/part.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, Stack, until, type Service } from "../../tools/test/lib/stack.ts";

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
  /** The app was up and had disk space, so it must have accepted everything. */
  mustAccept: boolean;
  /** Only the app was away, until this second: the gate holds what comes meanwhile. */
  heldUntil?: number;
  /** Only one database was killed: from before that until all worked again. */
  alone?: [number, number];
}

const RATE = 300;
/** Capture waits for no database, so events and recordings take no longer than this while one of them
 * is killed. Measured: 27 kills of Postgres at most 153 ms, 17 outages of ClickHouse at most 752 ms, and once,
 * for a reason not found, 1,673 ms, 34 s after ClickHouse was killed. Logs, traces and flags may ask Postgres for 2 s. */
const LONGEST_MS = 1000;
const CAPTURE = ["/e/", "/batch/", "/i/v1/analytics/events", "/i/v0/ai", "/s/"];
/** Needs --only, because the checks have to allow other times then. */
const CLOCK = "clock-jumps";
const directory = results("crash");
const chosen = only?.split(",") ?? [];
/** Longer than every time limit of the server but the hour for a file of recordings. */
const outage = asked ?? (quick ? 8 : 120);
const problems: string[] = [];
const notes: Note[] = [];
// Logs and traces are refused when less than 5 GB are free.
const stack = await Stack.start({ ...app, gate, env: { ...app.env, ALLOW_PRIVATE_NETWORK: "true" }, diskGb: 8, clock: chosen.includes(CLOCK) });
let begin = Date.now();
const now = () => (Date.now() - begin) / 1000;

async function during(what: string, mustAccept: boolean, work: () => Promise<unknown>) {
  const from = now();
  console.log(`${from.toFixed(1).padStart(7)} s  ${what}`);
  await work();
  notes.push({ from, to: now(), what, mustAccept });
}

/** Starts what is down, and waits until all three work. */
async function recover(seconds = 90) {
  // The app is asked through the gate if there is one.
  for (const service of stack.parts) {
    if (!(await stack.running(service))) await stack.startService(service);
  }
  for (const service of SERVICES) await stack.ready(service, seconds);
}

const kill = (...services: Service[]) => async () => {
  const apart = between(0, 0.3);
  const others = services.filter((service) => service !== "app");
  const from = now();
  await during(`kill ${services.join(", ")}`, !services.includes("app"), async () => {
    // Not quite at the same time: which one is first makes a difference.
    await Promise.all([
      ...(services.includes("app") ? [stack.kill("app")] : []),
      ...others.map(async (service) => (await sleep(apart * 1000), stack.kill(service))),
    ]);
    await sleep(between(0, 2500));
  });
  await recover();
  const note = notes.at(-1);
  if (gate && note && services.join() === "app") note.heldUntil = now();
  if (note && services.length === 1 && services[0] !== "app") note.alone = [from, now()];
};

/** Only with --gate. */
const killGate = (withApp: boolean) => async () => {
  await during(withApp ? "kill gate and app" : "kill gate", false, async () => {
    await Promise.all([stack.kill("gate"), ...(withApp ? [stack.kill("app")] : [])]);
    await sleep(between(0, 1500));
  });
  await recover();
};

/** Only with --gate: as in an update, where the app may finish its work first. */
const restartApp = async () => {
  await during("restart app in order", false, () => stack.stopApp());
  await recover();
  const note = notes.at(-1);
  if (note) note.heldUntil = now();
};

/** Cuts while recordings are stored, with their stage and how long that takes. */
const cuts: { stage: string; line: string }[] = [];
let storeTakes = 0.3;
const cutStore = (frozen: boolean) => async () => {
  // Mostly within the time of a store, and sometimes a little later.
  const delay = random() < 0.8 ? random() * storeTakes * 1.1 : random() * 3;
  await during(frozen ? "power cut while recordings are stored" : "disks die while recordings are stored", false, async () => {
    const cut = await stack.cutStore(frozen, delay);
    if (cut.stored_after !== null) storeTakes = Math.max(0.05, (storeTakes + cut.stored_after) / 2);
    else if (cut.after > storeTakes) storeTakes = cut.after * 1.3;
    for (const service of ["postgres", "clickhouse"] as const) await stack.startService(service);
    for (const service of ["postgres", "clickhouse"] as const) await stack.ready(service, 90);
    const list = cut.files.map((file) => `location LIKE '%${file}%'`).join(" OR ");
    const rows = list ? Number(await stack.clickhouse(`SELECT count() FROM analytics.replay_blocks WHERE ${list}`)) : 0;
    const inside = cut.at_cut[1] !== null;
    // The files can be those of the batch before then.
    const stage = !inside ? "after the store" : cut.stored_after !== null ? "the next batch has begun" : !cut.files.length ? "before the file" : rows ? "file and rows, not the end" : "file, no rows";
    const line = `${(cut.after * 1000).toFixed(0)} ms after its beginning, ${stage}; batch ${cut.batch[0]} to ${cut.batch[1]}, on the disk ${cut.durable[0]} to ${cut.durable[1] ?? "-"}` +
      `; ${cut.files.length} files, ${rows} rows${cut.stored_after === null ? "" : `; it had taken ${(cut.stored_after * 1000).toFixed(0)} ms`}`;
    cuts.push({ stage, line });
    console.log(`           ${line}`);
  });
  await recover();
};

const ACTIONS: Record<string, () => Promise<void>> = {
  "kill-app": kill("app"),
  "kill-clickhouse": kill("clickhouse"),
  "kill-postgres": kill("postgres"),
  "kill-app-clickhouse": kill("app", "clickhouse"),
  "kill-app-postgres": kill("app", "postgres"),
  "restart-app-gate": restartApp,
  "kill-gate": killGate(false),
  "kill-app-gate": killGate(true),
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
  "disk-dies": async () => {
    await during("all disks die, then all is killed", false, () => stack.loseDisks());
    await recover();
  },
  "power-cut-recordings": cutStore(true),
  "disk-dies-recordings": cutStore(false),
  "power-cut-disk-full": async () => {
    await during("power cut with full disks", false, async () => {
      for (const service of SERVICES) await stack.fillDisk(service);
      await sleep(between(500, 2500));
      await stack.cutPower();
      // What was not synced has left some space.
      for (const service of SERVICES) await stack.fillDisk(service);
      // They may end, since Postgres needs space to recover, but must lose nothing.
      for (const service of SERVICES) await stack.startService(service);
      await sleep(between(2000, 5000));
      const down = await Promise.all(SERVICES.map(async (service) => ((await stack.running(service)) ? [] : [service])));
      console.log(`           ended without disk space: ${down.flat().join(", ") || "none"}`);
      await stack.freeDisks();
    });
    await recover();
  },
  "disk-full": () => full(...SERVICES),
  "disk-full-app": () => full("app"),
  "disk-full-clickhouse": () => full("clickhouse"),
  "disk-full-postgres": () => full("postgres"),
  "clickhouse-hangs": async () => {
    await stack.pause("clickhouse");
    await during("ClickHouse hangs", true, wait);
    await stack.resume("clickhouse");
    await recover();
  },
  "postgres-hangs": async () => {
    await stack.pause("postgres");
    await during("Postgres hangs", true, wait);
    await stack.resume("postgres");
    await recover();
  },
  "clickhouse-away": () => away("clickhouse"),
  "postgres-away": () => away("postgres"),
  "both-away": () => away("postgres", "clickhouse"),
  "restart-while-away": async () => {
    await Promise.all([stack.kill("postgres"), stack.kill("clickhouse")]);
    await sleep(2000);
    await during("kill app while both databases are away", false, async () => {
      await stack.kill("app");
      await stack.startService("app");
      await until("the app answers", 30, () => fetch(`${stack.directUrl}/_health`).then(() => true));
    });
    await during("both databases are away since before the start", true, wait);
    await recover();
  },
  "slow-databases": async () => {
    await during("both databases are slow", true, () => stack.slowDown(["postgres", "clickhouse"], wait));
    await recover();
  },
  "kill-while-updating": async () => {
    await during("kills during an update of the schemas", false, async () => {
      await stack.kill("app");
      await undoUpdates();
      for (let time = 0; time < 5; time++) {
        await stack.startService("app");
        await sleep(between(20, 900));
        const service = SERVICES[Math.floor(random() * 5)] ?? "app";
        await stack.kill(service).catch(() => "");
        await stack.kill("app").catch(() => "");
        if (service !== "app") {
          await stack.startService(service);
          await stack.ready(service, 60);
        }
      }
    });
    await recover();
  },
  [CLOCK]: async () => {
    for (const [text, seconds] of JUMPS) {
      stack.setClock(seconds);
      await during(`the clock is ${text}`, true, () => sleep(between(6, 12) * 1000));
      // What was planned with one clock is finished with another.
      if (random() < 0.5) await ACTIONS["kill-app"]();
    }
    stack.setClock(0);
    await recover();
  },
};

const DAY = 86_400;
const JUMPS: [string, number][] = [
  ["40 minutes ahead", 2400], ["40 minutes behind", -2400], ["3 days ahead", 3 * DAY], ["right", 0],
  ["3 days behind", -3 * DAY], ["2 days ahead", 2 * DAY],
];

const wait = () => sleep(outage * (asked ? 1 : between(0.7, 1)) * 1000);

async function away(...services: Service[]) {
  const from = now();
  for (const service of services) await stack.kill(service);
  await during(`${services.join(" and ")} away`, true, wait);
  await recover();
  const note = notes.at(-1);
  if (note && services.length === 1) note.alone = [from, now()];
}

async function full(...services: Service[]) {
  await during(`no disk space for ${services.join(", ")}`, !services.includes("app"), async () => {
    for (const service of services) await stack.fillDisk(service);
    await sleep(outage * (asked ? 1 : between(0.5, 1)) * 1000);
    await stack.freeDisks();
  });
  await recover();
}

/** Takes back the last migration of each database that can be taken back with data. */
async function undoUpdates() {
  await stack.sql("DROP TABLE early_access_features CASCADE; DELETE FROM _sqlx_migrations WHERE version = 25;");
  const migration = readFileSync(new URL("../../migrations/clickhouse/0003_property_columns.sql", import.meta.url), "utf8");
  const columns = [...migration.matchAll(/ADD COLUMN IF NOT EXISTS (\w+)/g)].map(([, name]) => `DROP COLUMN ${name}`);
  await stack.clickhouse(
    // Sessions are made from these columns, by a view of a later migration, which another one changes.
    `DROP VIEW analytics.sessions_from_events SYNC;
     ALTER TABLE analytics.events ${columns.join(", ")} SETTINGS mutations_sync = 2;
     DELETE FROM analytics.schema_migrations WHERE name IN ('0003_property_columns', '0013_sessions', '0015_session_counts');`,
  );
}

/** The first start, cut off again and again, must end with the same schemas as one that was not. */
async function firstStart() {
  const wanted = await stack.schema();
  await stack.kill("app");
  await stack.emptyDatabases();
  for (let time = 0; time < (quick ? 8 : 25); time++) {
    await stack.startService("app");
    await sleep(between(20, 2500));
    const service = SERVICES[Math.floor(random() * 6)] ?? "app";
    await stack.kill(service);
    if (service !== "app") {
      await sleep(between(0, 300));
      await stack.kill("app");
      await stack.startService(service);
      await stack.ready(service, 60);
    }
  }
  await recover();
  const found = await stack.schema();
  // The sequence of the tests went with the database.
  await stack.sql("CREATE SEQUENCE test_ids START 1000000;");
  const lines = (text: string) => text.split("\n").filter((line) => line.trim());
  const different = [...lines(wanted).filter((line) => !found.includes(line)), ...lines(found).filter((line) => !wanted.includes(line))];
  if (different.length) problems.push(`the schemas differ after a first start that was cut off: ${different.slice(0, 3).join(" | ")}`);
  else console.log("first start: the schemas are the same");
}

const others: Record<string, string> = {};

/** Exceptions, AI events, logs and spans are there, and sessions are what the events say. */
/** Plays every recording. Each upload has three events, and the same page in all of them. */
async function play(load: LoadReport, key: string, team: number | string) {
  const rows = (await stack.clickhouse("SELECT session_id, count(), uniqExact(block_id), sum(event_count) FROM analytics.replay_blocks GROUP BY session_id")).trim().split("\n");
  const pages = new Set<string>();
  let uploads = 0, wrong = 0, twice = 0;
  for (const row of rows) {
    const [session, count, blocks, events] = row.split("\t");
    const answer = await fetch(`${stack.directUrl}/api/projects/${team}/session_recordings/${session}/snapshots`, { headers: { authorization: `Bearer ${key}` } });
    const lines = (await answer.text()).split("\n").filter(Boolean).map((line) => JSON.parse(line)[1]);
    const of = (type: number) => lines.filter((event) => event.type === type);
    const ids = new Set(of(5).map((event) => event.data.payload.uuid));
    for (const event of of(2)) pages.add(createHash("sha256").update(JSON.stringify(event.data)).digest("hex"));
    const whole = [2, 4, 5].every((type) => of(type).length === ids.size) && lines.length === 3 * ids.size;
    if (!answer.ok || !whole || ids.size !== Number(blocks) || Number(events) !== lines.length) wrong += 1;
    if (count !== blocks) twice += 1;
    uploads += ids.size;
  }
  others.played = `${rows.length} recordings with ${uploads} of ${load.acknowledged_replays} uploads, ${wrong} not whole, ${twice} with a block twice, ${pages.size} different page`;
  // One that got no answer may be there too.
  if (uploads < load.acknowledged_replays || wrong || pages.size !== 1) problems.push(`played ${others.played}`);
}

async function checkOthers(load: LoadReport, settle: number) {
  const run = `run-${seed}`;
  const ofEvents = (event: string) =>
    `SELECT toString(uuid) FROM analytics.events FINAL WHERE event = '${event}' AND JSONExtractString(properties, 'lt_others') = '${run}'`;
  // Logs and spans have no versions: without FINAL each upload must be there once.
  const kinds: [string, string][] = [
    ["exception", ofEvents("$exception")],
    ["ai", ofEvents("$ai_generation")],
    ["log", `SELECT body FROM analytics.logs WHERE service_name = '${run}'`],
    ["span", `SELECT name FROM analytics.trace_spans WHERE service_name = '${run}'`],
  ];
  const count = async (kind: string, sql: string) => {
    const wanted = load.acknowledged_others[kind] ?? [];
    const found = (await stack.clickhouse(sql)).split("\n").filter(Boolean);
    const there = new Set(found);
    return { wanted, missing: wanted.filter((id) => !there.has(id)).length, twice: found.filter((id, at) => found.indexOf(id) !== at) };
  };
  const deadline = Date.now() + settle * 1000;
  for (const [kind, sql] of kinds) {
    while ((await count(kind, sql)).missing && Date.now() < deadline) await sleep(2000);
  }
  // A repeat from the last seconds can still wait in the log, although nothing is missing.
  await sleep(10_000);
  for (const [kind, sql] of kinds) {
    const { wanted, missing, twice } = await count(kind, sql);
    const doubled = twice.length;
    // The first part of an id is its time, which tells the disturbance.
    const times = twice.slice(0, 5).map((id) => `${id} sent at ${((parseInt(id.replace("-", "").slice(0, 12), 16) - begin) / 1000).toFixed(1)} s`);
    others[kind] = `${wanted.length - missing} of ${wanted.length} (${doubled} doubled)`;
    if (!wanted.length) problems.push(`no ${kind} was acknowledged`);
    if (missing) problems.push(`${missing} of ${wanted.length} acknowledged ${kind}s are missing`);
    if (doubled && !chosen.includes(CLOCK)) problems.push(`${doubled} ${kind}s are there more than once: ${times.join(", ")}`);
  }
  if (!standin) {
    const maps = await stack.sql("SELECT count(*) FROM error_symbol_sets WHERE is_fetched AND content_hash IS NOT NULL;");
    others.maps = maps.trim();
    if (others.maps === "0") problems.push("no source map was loaded, so no exception has waited for one");
  }
  // Days, sessions and ids, and how many pages these have seen.
  const sums = async (sql: string) => (await stack.clickhouse(sql)).trim();
  const events = await sums(
    `SELECT uniqExact(team_id, toDate(timestamp), session_id, distinct_id),
       uniqExactIf((team_id, session_id, distinct_id, uuid, timestamp), event IN ('$pageview', '$screen'))
     FROM analytics.events FINAL WHERE session_id != ''`);
  const sessions = await sums("SELECT count(), sum(length(pages)) FROM analytics.sessions FINAL");
  others.sessions = sessions.replace("\t", " with pages ");
  if (events !== sessions) problems.push(`sessions and their pages are ${sessions}, but the events say ${events}`);
}

const DEFAULT = Object.keys(ACTIONS).filter((name) => name !== CLOCK && !name.endsWith("-gate") && !name.endsWith("-recordings"));
/** Mostly the app alone, at many moments: also between storing an event and the answer,
 * when the gate sends the request again. */
const WITH_GATE = [
  ...Array<string>(12).fill("kill-app"), ...Array<string>(4).fill("kill-gate"), "kill-app-gate", "kill-app-gate",
  "restart-app-gate", "restart-app-gate", "restart-app-gate",
  "kill-while-recovering", "kill-while-updating", "kill-app-clickhouse", "kill-app-postgres", "kill-all", "power-cut", "restart-while-away",
];
const WANTED = chosen.length ? chosen : gate ? WITH_GATE : DEFAULT;
const FIRST = "first-start";
const timeOf = (name: string) => (/away|hangs|slow|full/.test(name) ? outage + 8 : name === CLOCK ? 70 : name === FIRST ? 90 : 12);
/** PART=1/4: each kind is in one of the parts, as long and under as much load as in a whole run. */
const OWN = share(!standin && (!only || only.includes("updating")) ? [...WANTED, FIRST] : WANTED, timeOf);
const NAMES = OWN.filter((name) => name !== FIRST);
if (!NAMES.length) throw new Error("this part has nothing to do: take fewer parts");
const unknown = NAMES.find((name) => !ACTIONS[name]);
if (unknown) throw new Error(`unknown action ${unknown}: ${Object.keys(ACTIONS).join(", ")}`);
/** Seconds for one of each. */
const once = NAMES.reduce((sum, name) => sum + timeOf(name), 5);
const duration = minutes ? minutes * 60 : quick || part.count > 1 ? once : Math.max(20 * 60, once);

/** Every kind once in random order, then again. */
function* plan(): Generator<string> {
  for (;;) {
    const left = [...NAMES];
    while (left.length) yield left.splice(Math.floor(random() * left.length), 1)[0];
  }
}

if (part.count > 1) console.log(`crash: part ${part.index} of ${part.count}: ${OWN.join(", ")}`);
console.log(`crash: ${(duration / 60).toFixed(1)} min, seed ${seed}, results in ${directory}`);
/** Small writes with a sync of its own on the same disk of the machine, ten times a second: whether
 * the machine stood still when requests waited. When it began, ms for the write, ms that the timer was late. */
const probed: [number, number, number][] = [];
/** Once a second: when, MB that wait to be written and that are being written, and the share of the last
 * second in which some program waited for the disk, in %. Linux writes what nobody synced after about 30 s. */
const disk: [number, number, number, number][] = [];
function lookAtDisk() {
  const memory = readFileSync("/proc/meminfo", "utf8");
  const mb = (name: string) => Number(memory.match(new RegExp(`^${name}: +(\\d+)`, "m"))?.[1] ?? 0) / 1024;
  const waited = Number(readFileSync("/proc/pressure/io", "utf8").match(/^some .*total=(\d+)/m)?.[1] ?? 0);
  const at = now();
  if (diskBefore) disk.push([at, mb("Dirty"), mb("Writeback"), (waited - diskBefore[1]) / 10_000 / (at - diskBefore[0])]);
  diskBefore = [at, waited];
}
let diskBefore: [number, number] | undefined;
let probing = true;
async function probe() {
  const file = await open(join(directory, "probe"), "w");
  while (probing) {
    if (!diskBefore || now() - diskBefore[0] >= 1) lookAtDisk();
    const asked = performance.now();
    await sleep(100);
    const late = performance.now() - asked - 100;
    const from = now();
    const began = performance.now();
    await file.write(Buffer.alloc(4096, 1), 0, 4096, 0);
    await file.datasync();
    probed.push([from, performance.now() - began, late]);
  }
  await file.close();
}
let isUp = true;
let load: LoadReport;
let checked: Awaited<ReturnType<typeof check>>;
const done: string[] = [];
try {
  if (OWN.includes(FIRST)) await firstStart();
  const accounts = await seedAccounts(stack, ["crash"]);
  const [team] = accounts.teams;
  await seedFlags(stack, team, LOAD_FLAGS);
  // Some exceptions wait for their source maps while services are killed.
  const scripts = standin ? undefined : await stack.neighbour(join(import.meta.dirname, "scripts.mjs"));
  await stack.settle();
  begin = Date.now();
  // Longer than SDKs try, so that the run shows what the server does with everything.
  // About 75 requests a second wait while the app has no disk space, up to two minutes.
  const dense = NAMES.every((name) => name.endsWith("-recordings")) ? { "replay-per-event": 0.03 } : {};
  const options = { ...dense, attempts: 100_000, "max-delay-ms": quick ? 2000 : 5000, "max-open": 20_000, grace: 90, resend: 0.02, "others-per-event": standin ? 0 : 0.01, ...(scripts && { scripts }) };
  const loading = generate(stack, team, directory, seed, [{ seconds: duration, from: RATE, to: RATE }], options);
  loading.catch(() => {});
  const looking = probe();
  looking.catch(() => {});
  await sleep(3000);
  try {
    for (const name of plan()) {
      // In a quick run or a part every kind comes once, also if that takes a little longer.
      const once = done.length < NAMES.length;
      if (now() > duration - 5 && !((quick || part.count > 1) && once)) break;
      if (quick && !once) break;
      await ACTIONS[name]();
      done.push(name);
      await sleep(between(500, quick ? 2500 : 15_000));
    }
  } catch (error) {
    isUp = false;
    problems.push(`after ${notes.at(-1)?.what}: ${error instanceof Error ? error.message : error}`);
    // All that comes back from a VM is the output.
    console.log(await stack.state());
    // Late is bad, but lost would be worse, so the data is looked at all the same.
    const since = Date.now();
    isUp = await recover(600).then(() => true, () => false);
    console.log(isUp ? `All is up again after ${Math.round((Date.now() - since) / 1000)} s more.` : `Still not up after 10 minutes more.\n${await stack.state()}`);
  }
  load = await loading;
  probing = false;
  await looking;
  if (isUp) checked = await check(stack, accounts, team, directory, seed, quick && !asked ? 90 : 600, chosen.includes(CLOCK) ? 3 * DAY : 0);
  // The stand-in knows events and recordings only.
  if (isUp && !standin) await checkOthers(load, quick && !asked ? 90 : 600);
  if (isUp && !standin) await play(load, accounts.apiKey, team.id);
  for (const service of stack.parts) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 5000));
} finally {
  await Stack.clean();
}

if (gate) {
  // The gate gives up after 30 s, longer than any restart here and than the generator waits.
  const gone = Object.entries(load.violations).filter(([text]) => text.endsWith("status 502"));
  for (const [text, count] of gone) problems.push(`the gate gave up: ${text} (${count} times)`);
  load.violations = Object.fromEntries(Object.entries(load.violations).filter(([text]) => !text.endsWith("status 502")));
  for (const note of notes) {
    if (note.heldUntil === undefined) continue;
    for (const [ms, path, events] of load.unanswered) {
      const at = (load.started_ms + ms - begin) / 1000;
      if (at < note.from || at > note.heldUntil) continue;
      problems.push(`${path} with ${events} events got no answer at ${at.toFixed(2)} s, while only the app restarted (from ${note.from.toFixed(2)} to ${note.heldUntil.toFixed(2)} s)`);
    }
  }
}
problems.push(...judge(load, checked));
// Which kind of request waited, over the whole run.
for (const [path, times] of Object.entries(load.latency_of_200)) console.log(`answers of ${path}: ${JSON.stringify(times)}`);
for (const note of notes.filter((note) => note.mustAccept)) {
  // The slowest request by the second in which it was sent, against the ten seconds before.
  const slowest = (from: number, to: number) => load.sent.slice(Math.max(0, Math.floor(from)), Math.ceil(to)).map(([, ms]) => Math.round(ms));
  const during = slowest(note.from, note.to + 3);
  console.log(`${note.from.toFixed(1).padStart(7)} s  ${note.what}: slowest request ${Math.max(0, ...during)} ms, before ${Math.max(0, ...slowest(note.from - 10, note.from))} ms` +
    (during.length <= 8 ? `; each second ${during.join(", ")} ms; accepted ${load.timeline.slice(Math.floor(note.from), Math.ceil(note.to + 3)).map(([events]) => events).join(", ")}` : ""));
  // Whole seconds inside the outage, without its edges. The last outage can go on after the load.
  const inside = load.timeline.slice(Math.ceil(note.from) + 1, Math.floor(Math.min(note.to, duration)));
  const sum = (index: number) => inside.reduce((all, second) => all + second[index], 0);
  // Requests can break off for reasons of their own. One second alone says nothing: how many events
  // come in a second varies, and in a simulation 6 % of single seconds had fewer than 80 % of them
  // although nothing waited, but never two in a row. A shorter stop is found by LONGEST_MS.
  if (inside.length < 2 && note.to - note.from > 5) console.log(`           too little load during "${note.what}" at ${note.from.toFixed(0)} s to judge how much was accepted`);
  if (inside.length > 1 && sum(0) < RATE * inside.length * 0.8) {
    problems.push(`only ${sum(0)} of about ${RATE * inside.length} events were accepted during "${note.what}" at ${note.from.toFixed(0)} s, ${sum(1)} refused, ${sum(2)} without an answer`);
  }
}
/** What the machine did then: a stop that this shows too is not one of the server. */
const machine = (from: number, to: number) => {
  const then = probed.filter(([at, wrote]) => at < to && at + wrote / 1000 > from);
  const most = (index: 1 | 2 | 3) => Math.round(Math.max(0, ...disk.filter(([at]) => at > from - 1 && at < to + 1).map((one) => one[index])));
  return `${Math.round(Math.max(0, ...then.map(([, wrote]) => wrote)))} ms for a write of the test itself, its timer up to ${Math.round(Math.max(0, ...then.map(([, , late]) => late)))} ms late, up to ${most(1)} MB waited to be written, ${most(2)} MB were being written, programs waited for the disk ${most(3)} % of a second`;
};
let longest = 0;
for (const { what, alone } of notes) {
  if (!alone) continue;
  // Those too that were sent before and still waited then.
  const waited = load.slow
    .map(([ms, path, took]) => ({ at: (load.started_ms + ms - begin) / 1000, path, took }))
    .filter(({ at, path, took }) => CAPTURE.includes(path) && at < alone[1] && at + took / 1000 > alone[0]);
  const worst = waited.sort((a, b) => b.took - a.took)[0];
  longest = Math.max(longest, worst?.took ?? 0);
  if (worst && worst.took > LONGEST_MS) {
    const count = waited.filter(({ took }) => took > LONGEST_MS).length;
    problems.push(`${count} requests with events or recordings took longer than ${LONGEST_MS} ms during "${what}" at ${alone[0].toFixed(0)} s, the longest ${worst.took} ms (${worst.path} at ${worst.at.toFixed(1)} s); then ${machine(worst.at, worst.at + worst.took / 1000)}`);
  }
}
// All moments in which capture waited, also without an outage, and what the machine did then.
const waits = load.slow
  .filter(([, path]) => CAPTURE.includes(path))
  .map(([ms, , took]) => ({ from: (load.started_ms + ms - begin) / 1000, took }))
  .sort((a, b) => a.from - b.from);
const stops: { from: number; to: number; count: number; longest: number }[] = [];
for (const { from, took } of waits) {
  const last = stops.at(-1);
  const to = from + took / 1000;
  if (last && from <= last.to) Object.assign(last, { to: Math.max(last.to, to), count: last.count + 1, longest: Math.max(last.longest, took) });
  else stops.push({ from, to, count: 1, longest: took });
}
console.log(`capture took over 500 ms at ${stops.length} moments; over the whole run: ${probed.length ? machine(0, Infinity) : "no probe"}`);
for (const { from, to, count, longest } of stops.slice(0, 40)) console.log(`${from.toFixed(1).padStart(7)} s  ${count} requests waited, the longest ${longest} ms; then ${machine(from, to)}`);
if (load.slow.length >= 100_000) problems.push("too many slow requests to look at each");
const alone = notes.filter((note) => note.alone).length;
if (alone) console.log(`${alone} times only one database was killed: longest request with events or recordings ${longest || "under 500"} ms`);
const lines = [
  "# Crashes",
  "",
  `${new Date().toISOString()}, seed ${seed}, ${(duration / 60).toFixed(1)} min, ${done.length} disturbances.`,
  "",
  problems.length ? "**Failed**" : "**Passed**",
  ...problems.map((problem) => `- ${problem}`),
  "",
  gate ? "Sent through the gate." : "Sent straight to the app.",
  `Offered ${load.offered_events} events, acknowledged ${load.acknowledged_events}, open ${load.open_events}.`,
  checked
    ? `Visible ${checked.events.visible}, missing ${checked.events.missing_count}, doubled ${checked.events.doubled_count}. ` +
      `${checked.events.stored_without_acknowledgement} more were stored without an answer. ` +
      `${checked.compared} compared in full, ${checked.wrong_count} differences. Recordings: ${checked.replays.visible} of ${load.acknowledged_replays}. ` +
      `All visible ${checked.seconds_until_visible.toFixed(0)} s after the end.`
    : "Not checked.",
  "",
  `Also there: ${Object.entries(others).map(([kind, text]) => `${kind} ${text}`).join(", ") || "not checked"}.`,
  "",
  ...(cuts.length ? [`Cuts while recordings were stored: ${cuts.filter(({ stage }) => stage !== "after the store").length} of ${cuts.length}.`, ...cuts.map(({ line }) => `- ${line}`), ""] : []),
  "| From s | To s | What |",
  "|---|---|---|",
  ...notes.map((note) => `| ${note.from.toFixed(1)} | ${note.to.toFixed(1)} | ${note.what} |`),
  "",
];
writeFileSync(join(directory, "report.md"), lines.join("\n"));
writeFileSync(join(directory, "report.json"), JSON.stringify({ seed, problems, notes, load, checked }, null, 1));
console.log(lines.slice(4).join("\n"));
finish("crash", problems, directory);
