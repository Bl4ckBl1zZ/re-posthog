// The real image with deploy/compose.yml, everything at once, for hours. See docs/testing.md.
import { randomUUID } from "node:crypto";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { Api } from "../../tools/test/lib/api.ts";
import { AwakeClock } from "../../tools/test/lib/awake.ts";
import { ComposeStack } from "../../tools/test/lib/compose.ts";
import { check, generate, judge, stopTools, type CheckReport, type LoadReport } from "../../tools/test/lib/load.ts";
import { finish, image, minutes, seed } from "../../tools/test/lib/options.ts";
import { growth, leaks, Sampler } from "../../tools/test/lib/sampler.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags } from "../../tools/test/lib/seed.ts";
import { results, SERVICES, until, type Service } from "../../tools/test/lib/stack.ts";
import type { Received } from "./standin.ts";

const seconds = (minutes ?? 360) * 60;
const RATE = 40;
/** After it the app is left alone, to see whether it grows. */
const APP_RESTARTS_UNTIL = seconds * 0.45;
const RESTARTS_EVERY = Math.max(20, Math.min(600, seconds / 8));
/** Until everything that is late has been done. */
const SETTLE = 180;
/**
 * Disk in MB: what may be there without events, and for a million of them. From runs of 3 and
 * 27 minutes on 23 December 2026, with 7,200 and 64,800 events, and some room.
 */
const BUDGETS: Record<Service, { base: number; perMillion: number }> = {
  // Measured: 2,350 a million for the log, which keeps everything for 48 hours, and 60 for
  // recordings, one for 100 events.
  app: { base: 100, perMillion: 2800 },
  // Measured: 76 at the end, 4 of them for the last 58,000 events. It keeps 80 of its write-ahead log.
  postgres: { base: 250, perMillion: 200 },
  // Measured: from 93 to 134 after 10 minutes, up and down with parts that were merged.
  clickhouse: { base: 250, perMillion: 300 },
};

const directory = results("soak");
const problems: string[] = [];
/** What a computer that slept can cause, and is no sign of a fault then. */
const late: string[] = [];
const notes: { from: number; to: number; what: string }[] = [];
console.log(`soak: ${(seconds / 60).toFixed(0)} min of ${image}, seed ${seed}, results in ${directory}`);

const last = { dateRange: { date_from: "-7d" } };
const node = (event: string, more = {}) => ({ kind: "EventsNode", event, ...more });
/** Somebody opens one after the other, always without the cache. */
const QUERIES: Record<string, object> = {
  "trend by hour": { kind: "TrendsQuery", ...last, interval: "hour", series: [node("$pageview"), node("order completed")] },
  "trend with a breakdown": { kind: "TrendsQuery", ...last, series: [node("$pageview", { math: "dau" })], breakdownFilter: { breakdown: "$pathname", breakdown_type: "event" } },
  funnel: { kind: "FunnelsQuery", ...last, series: [node("$pageview"), node("$autocapture"), node("item added")] },
  retention: { kind: "RetentionQuery", ...last, retentionFilter: { period: "Day", totalIntervals: 7 } },
  "SQL over all events": { kind: "HogQLQuery", query: "SELECT event, count(), uniq(person_id) FROM events GROUP BY event ORDER BY count() DESC" },
  "newest events": { kind: "HogQLQuery", query: "SELECT event, distinct_id, properties FROM events ORDER BY timestamp DESC LIMIT 100" },
};

const stack = await ComposeStack.start(image ?? "");
const clock = new AwakeClock(({ at, seconds }) => {
  notes.push({ from: at, to: at + 45, what: `the computer stood still for ${seconds.toFixed(0)} s, asleep or far too busy` });
  console.log(`${at.toFixed(0).padStart(6)} s  the computer stood still for ${seconds.toFixed(0)} s`);
});
/** Without the time that the computer slept. */
const now = () => clock.now();
let isRunning = true;
/** Somebody ended the run. */
let stopped = "";
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"] as const) {
  process.on(signal, () => {
    stopped ||= signal;
    stopTools();
  });
}
const goOn = () => {
  if (stopped) throw new Error(`stopped with ${stopped}`);
};
/** Something was away shortly before, so a query may fail. */
const isDisturbed = (from: number) => notes.some((note) => from < note.to + 15 && now() > note.from);

interface Watched {
  at: number;
  appFiles?: number;
  clickhouseFiles?: number;
  /** Jobs and deliveries that should have run a minute ago. */
  lateJobs?: number;
  lateDeliveries?: number;
  gateMb?: number;
  diskMb: Record<Service, number>;
}
const watched: Watched[] = [];
const times = new Map<string, number[]>();
let load: LoadReport | undefined;
let checked: CheckReport | undefined;
let usage: Awaited<ReturnType<Sampler["end"]>> | undefined;
const disk = {} as Record<Service, { start: number; end: number }>;
const facts: [string, string | number][] = [];

let sampler: Sampler | undefined;

const LATE = `SELECT
  (SELECT count(*) FROM jobs WHERE state = 'ready' AND run_at < now() - interval '1 minute'),
  (SELECT count(*) FROM destination_deliveries WHERE status = 'pending' AND next_at < now() - interval '1 minute');`;
async function watch(): Promise<Watched> {
  const counts = await stack.sql(LATE).catch(() => "");
  const [lateJobs, lateDeliveries] = counts.trim() ? counts.trim().split("|").map(Number) : [];
  const [appFiles, clickhouseFiles] = [await stack.openFiles("app"), await stack.openFiles("clickhouse")];
  const gateMb = (await stack.gate())?.memoryMb;
  const diskMb = {} as Watched["diskMb"];
  for (const service of SERVICES) diskMb[service] = await stack.diskMb(service);
  return { at: now(), appFiles, clickhouseFiles, lateJobs, lateDeliveries, gateMb, diskMb };
}

const round = (value: number | undefined, digits = 0) => (value === undefined ? "" : value.toFixed(digits));
const most = (pick: (it: Watched) => number | undefined) => Math.max(0, ...watched.map((it) => pick(it) ?? 0));
const middle = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];
function report(verdict: string): string {
  return [
    "# Soak",
    "",
    `${new Date().toISOString()}, ${image}, seed ${seed}, ${round(seconds / 60)} min at ${RATE} events a second, limits of deploy/compose.yml.`,
    "",
    verdict,
    ...problems.slice(0, 40).map((problem) => `- ${problem}`),
    ...(late.length ? ["", "Not counted, since the computer stood still:", ...late.slice(0, 20).map((text) => `- ${text}`)] : []),
    "",
    "| | CPU avg % | CPU p95 % | RAM start MB | RAM end MB | RAM peak MB | with cache MB | disk before MB | disk after MB |",
    "|---|---|---|---|---|---|---|---|---|",
    ...SERVICES.map((service) => {
      const s = usage?.services[service];
      const cells = [s?.cpuAverage, s?.cpuP95, s?.anonymousStart, s?.anonymousEnd, s?.anonymousPeak, s?.memoryPeak, disk[service]?.start, disk[service]?.end];
      return `| ${service} | ${cells.map((cell) => round(cell)).join(" | ")} |`;
    }),
    "",
    `Memory growth of the app since its last start: ${round(usage?.growth.mb, 1)} MB, ${usage?.growth.steady ? "steady" : "not steady"}.`,
    "",
    "| | |",
    "|---|---|",
    `| events acknowledged / visible | ${load?.acknowledged_events ?? "not known"} / ${checked?.events.visible ?? "not checked"} |`,
    `| missing / doubled / unknown | ${checked ? `${checked.events.missing_count} / ${checked.events.doubled_count} / ${checked.events.foreign_count}` : "not checked"} |`,
    `| recording uploads acknowledged / visible | ${load?.acknowledged_replays ?? "not known"} / ${checked?.replays.visible ?? "not checked"} |`,
    `| seconds until all were visible | ${round(checked?.seconds_until_visible, 1)} |`,
    ...facts.map(([what, value]) => `| ${what} | ${value} |`),
    `| open files, most: app / ClickHouse | ${most((it) => it.appFiles)} / ${most((it) => it.clickhouseFiles)} |`,
    `| more than a minute late, most: jobs / deliveries | ${most((it) => it.lateJobs)} / ${most((it) => it.lateDeliveries)} |`,
    "",
    "| At s | files app | files ClickHouse | gate MB | disk Postgres MB | disk ClickHouse MB | disk app MB |",
    "|---|---|---|---|---|---|---|",
    // Ten of them are enough to see how it goes on.
    ...watched.filter((_, n) => n % Math.ceil(watched.length / 10) === 0 || n === watched.length - 1).map((it) =>
      `| ${[it.at, it.appFiles, it.clickhouseFiles, it.gateMb, it.diskMb.postgres, it.diskMb.clickhouse, it.diskMb.app].map((value) => round(value)).join(" | ")} |`),
    "",
    "| Query | times | p50 ms | max ms |",
    "|---|---|---|---|",
    ...[...times].map(([what, all]) => `| ${what} | ${all.length} | ${round(middle(all))} | ${round(Math.max(...all))} |`),
    "",
    "| From s | Ready after s | What |",
    "|---|---|---|",
    ...notes.map((note) => `| ${round(note.from)} | ${round(note.to - note.from, 1)} | ${note.what} |`),
    "",
  ].join("\n");
}
const save = (verdict: string) => writeFileSync(join(directory, "report.md"), report(verdict));

try {
  const url = await stack.runStandin("tests/soak", "standin.ts");
  const accounts = await seedAccounts(stack, ["soak"]);
  const [team] = accounts.teams;
  await seedFlags(stack, team, LOAD_FLAGS);
  const api = new Api(stack.directUrl, accounts);
  const make = async (path: string, body: object, method = "POST"): Promise<any> => {
    const response = await fetch(`${stack.directUrl}/api/projects/${team.id}/${path}`, {
      method, body: JSON.stringify(body),
      headers: { authorization: `Bearer ${accounts.apiKey}`, "content-type": "application/json" },
    });
    const text = await response.text();
    if (!response.ok) throw new Error(`${path} answered ${response.status}: ${text.slice(0, 300)}`);
    return JSON.parse(text);
  };
  const only = (...events: string[]) => ({ events: events.map((id) => ({ id, type: "events" })) });
  await make("destinations", {
    name: "Webhook", template_id: "webhook", filters: only("subscription changed"),
    inputs: { url: `${url}/hook`, body: { uuid: "{event.uuid}", event: "{event}", person: "{person}" } },
  });
  await make("destinations", {
    name: "Chat", template_id: "slack", inputs: { url: `${url}/chat`, text: "{event.uuid}" },
    filters: { ...only("subscription changed"), properties: [{ key: "new_plan", type: "event", operator: "exact", value: ["plan-1"] }] },
  });
  for (const [name, event, path] of [
    ["New errors", "$error_tracking_issue_created", "errors"],
    ["Errors that are back", "$error_tracking_issue_reopened", "reopened"],
    ["Many more errors", "$error_tracking_issue_spiking", "spiking"],
  ] as const) {
    await make("destinations", {
      name, template_id: "webhook", filters: only(event), inputs: { url: `${url}/${path}`, body: { uuid: "{event.uuid}" } },
    });
  }
  // The generator sends 6 of each kind in 5 minutes, and a burst has 100.
  await make("error_tracking/spike_detection_config", { multiplier: 3, threshold: 50 }, "PATCH");
  const insight = await make("insights/", {
    name: "Views", query: { kind: "InsightVizNode", source: { kind: "TrendsQuery", interval: "hour", series: [node("$pageview")], dateRange: { date_from: "-1d" } } },
  });
  const alert = await make("alerts/", {
    insight: insight.id, name: "Many views", subscribed_users: [], calculation_interval: "real_time",
    condition: { type: "absolute_value" }, config: { type: "TrendsAlertConfig", series_index: 0, check_ongoing_interval: true },
    threshold: { configuration: { type: "absolute", bounds: { upper: 0 } } },
  });
  await make(`alerts/${alert.id}/destinations/`, { type: "webhook", webhook_url: `${url}/alert` });
  for (const service of SERVICES) disk[service] = { start: await stack.diskMb(service), end: 0 };

  sampler = new Sampler(stack, directory, seconds > 3600 ? 5 : 1);
  const samples = sampler;
  await samples.begin();
  const reader = (async () => {
    while (isRunning) {
      for (const [what, query] of Object.entries(QUERIES)) {
        const from = now();
        try {
          await api.run(team, query);
          times.set(what, [...(times.get(what) ?? []), (now() - from) * 1000]);
        } catch (error) {
          // The clock notices a pause a moment later.
          await sleep(1500);
          if (isRunning && !stopped && !isDisturbed(from)) problems.push(`at ${from.toFixed(0)} s: ${what}: ${String(error).slice(0, 200)}`);
        }
        await sleep(2000);
        if (!isRunning) return;
      }
    }
  })();
  const watcher = (async () => {
    while (isRunning) {
      watched.push(await watch());
      save("**Not finished.** This file is written again and again. If nothing runs any more, the run was ended from outside, such as " +
        "by a computer that was switched off. That says nothing about the app.");
      await sleep(Math.max(5, Math.min(60, seconds / 60)) * 1000);
    }
  })();
  const disturber = (async () => {
    const [restart, kill] = [stack.restart.bind(stack), stack.kill.bind(stack)];
    type Step = [string, Service, (service: Service) => Promise<void>];
    const apps: Step[] = [["restart", "app", restart], ["kill", "app", kill]];
    const databases: Step[] = [
      ["kill", "clickhouse", kill], ["restart", "postgres", restart], ["restart", "clickhouse", restart], ["kill", "postgres", kill],
    ];
    let appSince = 0;
    for (let step = 0; ; step++) {
      await sleep(RESTARTS_EVERY * 1000);
      const from = now();
      if (from > seconds * 0.9) return appSince;
      const isEarly = from < APP_RESTARTS_UNTIL;
      const [how, service, act] = isEarly && step % 2 === 0 ? apps[(step / 2) % 2] : databases[Math.floor(isEarly ? step / 2 : step) % 4];
      const note = { from, to: Infinity, what: `${how} ${service}` };
      notes.push(note);
      await act(service);
      for (const each of SERVICES) await stack.ready(each, 120);
      note.to = now();
      console.log(`${from.toFixed(0).padStart(6)} s  ${note.what}, ready after ${(note.to - from).toFixed(1)} s`);
      if (service === "app") appSince = samples.now();
    }
  })();
  // Now and then an issue is resolved, and comes again with the next exception. And an error
  // that nobody has seen comes 100 times at once.
  const errors = { bursts: 0, resolved: 0, unsure: 0 };
  const troublemaker = (async () => {
    const every = Math.max(40, Math.min(600, seconds / 5));
    for (let turn = 0; ; turn++) {
      await sleep(every * 1000);
      if (!isRunning || now() > Math.max(seconds * 0.6, seconds - 900)) return;
      const find = `SELECT id FROM error_issues WHERE team_id = ${team.id} AND name = 'Error${turn % 10}' AND status = 'active';`;
      const id = (await stack.sql(find).catch(() => "")).trim();
      if (id) {
        await make(`error_tracking/issues/${id}`, { status: "resolved" }, "PATCH").then(() => errors.resolved++, () => errors.unsure++);
      }
      const at = new Date().toISOString();
      const frame = { platform: "node:javascript", filename: "/srv/app/burst.js", function: `burst${turn}`, lineno: 1, colno: 1, in_app: true };
      const batch = Array.from({ length: 100 }, () => ({
        event: "$exception", uuid: randomUUID(), distinct_id: "soak-burst", timestamp: at,
        properties: { $lib: "posthog-node", $exception_list: [{ type: `Burst${turn}`, value: "all at once", stacktrace: { type: "raw", frames: [frame] } }] },
      }));
      await until("the burst is accepted", 120, async () => {
        const body = JSON.stringify({ api_key: team.token, sent_at: at, batch });
        return (await fetch(`${stack.directUrl}/batch/`, { method: "POST", body, headers: { "content-type": "application/json" }, signal: AbortSignal.timeout(10_000) })).ok;
      });
      errors.bursts++;
    }
  })();
  // The rest goes on and is awaited later, so a problem of it must not end the process.
  for (const part of [reader, watcher, disturber, troublemaker]) part.catch(() => {});
  const options = { attempts: 100_000, "max-delay-ms": 2000, grace: 120, resend: 0.02, "errors-per-event": 0.005 };
  load = await generate(stack, team, directory, seed, [{ seconds, from: RATE, to: RATE }], options);
  goOn();
  isRunning = false;
  const appSince = await disturber;
  await Promise.all([reader, watcher, troublemaker]);
  checked = await check(stack, accounts, team, directory, seed, SETTLE);
  goOn();
  usage = await samples.end(appSince);

  // What is late has its time, but not for ever.
  const OPEN = `SELECT (SELECT count(*) FROM jobs WHERE state = 'running' OR (state = 'ready' AND run_at <= now())),
    (SELECT count(*) FROM destination_deliveries WHERE status = 'pending');`;
  const deadline = now() + SETTLE;
  let open = "";
  while (now() < deadline) {
    goOn();
    open = (await stack.sql(OPEN)).trim();
    // Schedules make a job now and then, also when there is nothing to do.
    const [jobs, deliveries] = open.split("|").map(Number);
    if (jobs <= 3 && deliveries === 0) break;
    await sleep(1000);
  }
  const [jobs, deliveries] = open.split("|").map(Number);
  if (jobs > 3 || deliveries > 0) late.push(`${jobs} jobs and ${deliveries} deliveries still wait at the end`);
  const failed = (await stack.sql("SELECT kind || ': ' || left(coalesce(last_error, ''), 200) FROM jobs WHERE state = 'failed' LIMIT 10;")).trim();
  if (failed) late.push(...failed.split("\n").map((line) => `a job failed for good: ${line}`));

  // Destinations.
  const receiver = (await (await fetch(`${url}/received`)).json()) as Received;
  const hook = new Map(Object.entries(receiver.hook));
  const reasons = await stack.sql(`SELECT count(*) || ' deliveries: ' || status || ', ' || left(error, 200)
    FROM destination_deliveries WHERE error IS NOT NULL GROUP BY status, left(error, 200) ORDER BY count(*) DESC LIMIT 5;`);
  for (const reason of reasons.trim().split("\n").filter(Boolean)) facts.push(["with an error", reason]);
  const list = async (where: string) =>
    (await api.query(team, `SELECT toString(uuid) FROM events WHERE ${where} LIMIT 50000`)).map(([uuid]) => String(uuid));
  const wanted = await list("event = 'subscription changed'");
  const missing = wanted.filter((uuid) => !hook.has(uuid));
  if (wanted.length === 0) problems.push("there was no event for the webhook");
  if (missing.length) problems.push(`the webhook did not get ${missing.length} of ${wanted.length} events, such as ${missing[0]}`);
  const strange = [...hook].filter(([uuid, ids]) => ids.length !== 1 || !wanted.includes(uuid));
  if (strange.length) problems.push(`${strange.length} events came to the webhook with several ids, or are not stored`);
  const chats = await list("event = 'subscription changed' AND properties.new_plan = 'plan-1'");
  const doubled = Object.values(receiver.chat).filter((count) => count > 1).length;
  if (doubled) problems.push(`${doubled} messages came to the chat twice`);
  const lost = chats.filter((uuid) => !(uuid in receiver.chat)).length;
  // The server stopped while it was sent, and it says so: nobody knows whether it had arrived.
  const states = await stack.sql("SELECT d.name, status, count(*) FROM destination_deliveries JOIN destinations d ON d.id = destination_id GROUP BY 1, 2 ORDER BY 1, 2;");
  const given = Number(states.match(/^Chat\|failed\|(\d+)$/m)?.[1] ?? 0);
  if (lost > given) problems.push(`${lost} messages did not come to the chat, but only ${given} are listed as failed`);
  if (/^(?!Chat\|)[^|]+\|(failed|skipped)/m.test(states)) problems.push(`deliveries failed: ${states.trim().replaceAll("\n", ", ")}`);
  if (receiver.alerts === 0) problems.push("the alert sent nothing");
  if (receiver.unexpected.length) problems.push(`unexpected requests: ${receiver.unexpected.slice(0, 3).join(", ")}`);
  const [[rows, uuids]] = (await api.query(team, `SELECT count(), uniqExact(uuid) FROM events WHERE properties.lt_errors = 'run-${seed}'`)) as number[][];
  if (rows !== uuids || uuids < load.acknowledged_errors || uuids > load.offered_errors) {
    problems.push(`of ${load.acknowledged_errors} acknowledged exceptions, ${uuids} are stored, in ${rows} rows`);
  }
  const issues = Number(await stack.sql(`SELECT count(*) FROM error_issues WHERE team_id = ${team.id};`).catch(() => "NaN"));
  if (issues === 0) problems.push("the exceptions made no issue");
  const [created, reopened, spiking] = (["/errors", "/reopened", "/spiking"] as const).map((path) => receiver.issues[path].length);
  if (created !== issues) problems.push(`there are ${issues} new issues, but ${created} messages about them`);
  if (reopened < errors.resolved || reopened > errors.resolved + errors.unsure) {
    problems.push(`${errors.resolved} issues came back, but there are ${reopened} messages about them`);
  }
  // Only the last five minutes are looked at, which can pass while the computer sleeps.
  if (spiking < errors.bursts) late.push(`an error came 100 times at once ${errors.bursts} times, but there are ${spiking} messages about it`);
  if (spiking > errors.bursts) problems.push(`there are ${spiking} messages about ${errors.bursts} errors that came 100 times at once`);
  facts.push(
    ["events for the webhook / requests that came again with the same id", `${wanted.length} / ${receiver.repeated}`],
    ["events for the chat / not sent because the server stopped", `${chats.length} / ${lost}`],
    ["exceptions acknowledged / stored", `${load.acknowledged_errors} / ${uuids}`],
    ["issues / messages about new ones", `${issues} / ${created}`],
    ["issues that came back / messages", `${errors.resolved}${errors.unsure ? ` or ${errors.unsure} more` : ""} / ${reopened}`],
    ["errors that came 100 times at once / messages", `${errors.bursts} / ${spiking}`],
    ["messages of the alert", receiver.alerts],
  );

  for (const service of SERVICES) {
    writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 5000));
    if (!(await stack.running(service))) problems.push(`${service} is not running any more`);
    const crashes = await stack.crashes(service);
    if (crashes) problems.push(`${service} ended by itself ${crashes} times`);
    disk[service].end = await stack.diskMb(service);
    const { base, perMillion } = BUDGETS[service];
    const budget = base + (perMillion * load.acknowledged_events) / 1e6;
    if (disk[service].end > budget) problems.push(`${service} has ${disk[service].end} MB on disk, the budget is ${budget.toFixed(0)}`);
  }
  const gate = await stack.gate();
  if (gate && (!gate.isRunning || gate.restarts)) problems.push(`the gate ended by itself ${gate.restarts} times`);
  facts.push(["gate in front of the app", gate ? "yes" : "no"]);
  const log = await stack.diskMb("app", "log");
  facts.push(["log on disk at the end", `${log} MB`]);

  problems.push(...judge(load, checked));
  if (usage.outOfMemoryKills > 0) problems.push(`${usage.outOfMemoryKills} processes were killed for lack of memory`);
  if (leaks(usage.growth)) {
    problems.push(`the app's memory grows steadily: ${usage.growth.mb.toFixed(0)} MB in half the time since its last start, ${usage.growth.mbPerHour.toFixed(0)} MB per hour`);
  }
  const files = growth(watched.filter((it) => it.at > appSince + 10 && it.appFiles).map((it) => [it.at, it.appFiles ?? 0]));
  if (files.steady && files.mb > 20) problems.push(`the app keeps more and more files open: ${files.mb.toFixed(0)} more`);
} catch (error) {
  // What was found before stays, but the end of a run that somebody ended is no fault.
  if (!stopped) problems.push(error instanceof Error ? (error.stack ?? error.message) : String(error));
  usage ??= await sampler?.end().catch(() => undefined);
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 5000));
} finally {
  isRunning = false;
  clock.end();
  await ComposeStack.clean();
}

const { pauses } = clock;
// Without a pause there is no excuse. With one, only what is lost or wrong is a fault.
if (!pauses.length) problems.push(...late.splice(0));
const slept = pauses.length
  ? ` The computer stood still ${pauses.length} times, ${pauses.reduce((sum, pause) => sum + pause.seconds, 0).toFixed(0)} s in all: asleep or far too busy. That time is not in the numbers.`
  : "";
const verdict = stopped
  ? `**Stopped** from outside with ${stopped} after ${(now() / 60).toFixed(0)} of ${(seconds / 60).toFixed(0)} minutes, so nothing is known about lost events.`
  : problems.length ? "**Failed**" : "**Passed**";
save(verdict + slept);
writeFileSync(join(directory, "report.json"), JSON.stringify({ image, seed, seconds, stopped, pauses, problems, late, notes, usage, disk, watched, facts, queries: Object.fromEntries(times), load, checked }, null, 1));
console.log(report(verdict + slept));
if (stopped && !problems.length) {
  console.log(`\nsoak: stopped (seed ${seed})\n  results: ${directory}`);
  process.exit(4);
}
finish("soak", problems, directory);
