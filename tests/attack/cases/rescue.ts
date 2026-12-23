// The rescue of a server that an upload has stopped: an older version takes the upload and is killed again after each start.
// A new version then starts on the same data, with the same memory. It has to get past the upload, and everything that was
// acknowledged before and after it has to be there once. Runs only with RESCUE_IMAGE, the new version; `--image` is the old one.
import { randomBytes, randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { gzipSync } from "node:zlib";
import type { Case, Setting } from "../case.ts";
import { withKey } from "../world.ts";

export default { name: "rescue", run } satisfies Case;

const KB = 1000;
/** Small, so that the log gets full: two fifths are for events, one for logs. */
const LOG_BYTES = 320 * 1024 * 1024;
const BEFORE = 1000;
/** Kills after which the old version counts as stuck. */
const KILLS = 3;
/** Refused for so long and so often without taking anything, and the log is full. A start gives some refusals too. */
const [REFUSED_MS, REFUSALS] = [20_000, 100];
/** For all of the filling, and then for the new version, in seconds. */
const [FILLING, PATIENCE] = [420, 600];

type Kind = "events" | "logs";

async function run({ stack, client, world }: Setting) {
  const image = process.env.RESCUE_IMAGE;
  if (!image) return { problems: [], facts: [["rescue", "not run: there is no RESCUE_IMAGE"]] as [string, string][] };
  const kind: Kind = process.env.RESCUE_KIND === "logs" ? "logs" : "events";
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const say = (name: string, text: string) => {
    facts.push([`rescue (${kind}): ${name}`, text]);
    console.log(facts.at(-1)!.join(": "));
  };
  const team = world.team.id;
  const token = world.team.token;
  const headers = { ...withKey(token), "content-type": "application/json", "content-encoding": "gzip" };
  const mark = randomUUID().slice(0, 8);
  const rows = async (sql: string) => (await stack.clickhouse(`${sql} FORMAT TSV`)).split("\n").filter(Boolean);
  const held = () => {
    try {
      return stack.heldMb("app").all;
    } catch {
      return 0;
    }
  };

  /** What was answered with 200, and what was sent and has no answer: that may be there or not, but not twice. */
  const known = { events: new Set<string>(), logs: new Set<string>() };
  const open = { events: new Set<string>(), logs: new Set<string>() };
  const upload = (of: Kind, ids: string[], bytes: number): [string, Buffer] => {
    // Text that cannot be packed, or the log never gets full.
    const text = () => randomBytes(Math.ceil(bytes / 2)).toString("hex");
    if (of === "events") return ["/batch/", gzipSync(JSON.stringify({ api_key: token, batch: ids.map((uuid) => ({ event: `rescue ${mark}`, uuid, distinct_id: `rescue-${mark}`, timestamp: new Date().toISOString(), properties: { text: text() } })) }))];
    const time = `${Date.now()}000001`;
    return ["/i/v1/logs", gzipSync(JSON.stringify({ resourceLogs: [{ resource: { attributes: [{ key: "service.name", value: { stringValue: `rescue-${mark}` } }] }, scopeLogs: [{ logRecords: ids.map((id) => ({ timeUnixNano: time, severityText: "INFO", body: { stringValue: `${id} ${text()}` } })) }] }] }))];
  };
  /** Sends the same again until there is an answer, as an SDK does. Its status, or 0 at the end. */
  const send = async (of: Kind, many: number, bytes: number, end: number, tell?: (status: number) => boolean) => {
    const ids = Array.from({ length: many }, () => randomUUID());
    const [path, body] = upload(of, ids, bytes);
    ids.forEach((id) => open[of].add(id));
    while (Date.now() < end) {
      const { status } = await client.send({ method: "POST", path, headers, body });
      if (status === 200) {
        ids.forEach((id) => (open[of].delete(id), known[of].add(id)));
        tell?.(status);
        return 200;
      }
      if (tell?.(status)) return status;
      await sleep(100);
    }
    return 0;
  };
  const stored = async (of: Kind) => of === "events"
    ? rows(`SELECT toString(uuid) FROM analytics.events FINAL WHERE team_id = ${team} AND event = 'rescue ${mark}'`)
    : (await rows(`SELECT substring(body, 1, 36) FROM analytics.logs WHERE team_id = ${team} AND service_name = 'rescue-${mark}'`));
  const missing = async (of: Kind) => {
    const there = new Set(await stored(of));
    return [...known[of]].filter((id) => !there.has(id));
  };

  await stack.setApp({ LOG_MAX_BYTES: String(LOG_BYTES) });
  const soon = () => Date.now() + 60_000;
  for (let n = 0; n < BEFORE; n += 100) for (const of of ["events", "logs"] as const) await send(of, 100, 200, soon());
  for (let n = 0; n < 120 && ((await missing("events")).length || (await missing("logs")).length); n++) await sleep(500);
  const early = (await missing("events")).length + (await missing("logs")).length;
  if (early || known.events.size !== BEFORE || known.logs.size !== BEFORE) return { problems: [`rescue: the old version does not store ordinary uploads, so this shows nothing: ${early} missing`], facts };
  say("before the upload", `${known.events.size} events and ${known.logs.size} logs acknowledged and stored`);

  // The upload.
  const many = (count: number, one: (number: number) => string) => Array.from({ length: count }, (_, number) => one(number)).join(",");
  const tiny = new Array(105_000).fill('{"":0}').join(",");
  const poison = Array.from({ length: 8 }, () => randomUUID());
  const attribute = (key: string, value: string) => `{"key":"${key}","value":{"stringValue":"${value}"}}`;
  const [path, text] = kind === "events"
    ? ["/batch/", `{"api_key":"${token}","batch":[${poison.map((uuid, n) => `{"event":"stuck ${mark}","uuid":"${uuid}","distinct_id":"stuck-${mark}-${n}","properties":{"$set":{"a":[${tiny}]}}}`).join(",")}]}`]
    : ["/i/v1/logs", `{"resourceLogs":[{"resource":{"attributes":[${attribute("service.name", "x".repeat(400 * KB))}]},"scopeLogs":[{"logRecords":[{"timeUnixNano":"${Date.now()}000001","body":{"stringValue":"stuck ${mark}"},"attributes":[${many(5000, (n) => attribute(`k${n}`, "v"))}]}]}]}]}`];
  const crashes = await stack.crashes("app");
  const answer = await client.send({ method: "POST", path, headers, body: gzipSync(text) });
  say("the upload", `answered with ${answer.status}`);
  if (answer.status !== 200) return { problems: [`rescue: the old version did not take the upload: ${answer.status} ${answer.text.slice(0, 200)}`], facts };

  // While it is killed again and again it takes events in between, until its log is full.
  const start = Date.now();
  const end = start + FILLING * 1000;
  let refusedSince: number | undefined;
  let refusals = 0;
  let isFull = false;
  const tell = (status: number) => {
    if (status === 200) [refusedSince, refusals] = [undefined, 0];
    // 0 is a server that is not there. Only one that is there and refuses is full.
    else if (status === 503) {
      refusedSince ??= Date.now();
      refusals++;
    }
    isFull ||= refusedSince !== undefined && refusals >= REFUSALS && Date.now() - refusedSince > REFUSED_MS;
    return isFull;
  };
  const other: Kind = kind === "events" ? "logs" : "events";
  await Promise.all([
    ...Array.from({ length: 3 }, async () => {
      while (!isFull && Date.now() < end) await send(kind, 10, 100 * KB, end, tell);
    }),
    (async () => {
      while (!isFull && Date.now() < end) {
        await send(other, 10, 200, end, () => isFull);
        await sleep(500);
      }
    })(),
  ]);
  while ((await stack.crashes("app")) - crashes < KILLS && Date.now() < end) await sleep(1000);
  const kills = (await stack.crashes("app")) - crashes;
  const saysFull = /filling up.*Full/.test(await stack.logs("app", 20_000));
  say("the old version", `its own log ${saysFull ? "says" : "does not say"} that the disk log is full; killed ${kills} times in ${Math.round((Date.now() - start) / 1000)} s, ${isFull ? "its log is full and it takes nothing more" : "still took some at the end"}; acknowledged after the upload: ${known.events.size - BEFORE} events, ${known.logs.size - BEFORE} logs; without an answer: ${open.events.size} events, ${open.logs.size} logs`);
  if (kills < KILLS) return { problems: ["rescue: the old version is not stuck, so this shows nothing"], facts };
  if (!isFull) problems.push("rescue: the log did not get full, so that part is not shown");
  if (known[kind].size === BEFORE) problems.push(`rescue: no ${kind} were acknowledged after the upload, so that part is not shown`);
  const waiting = (await missing("events")).length + (await missing("logs")).length;
  say("acknowledged and not stored when it was stopped", String(waiting));

  // The new version, with the same memory.
  const from = Date.now();
  await stack.updateApp(image);
  let [most, isOver] = [0, false];
  const watch = (async () => {
    while (!isOver) {
      most = Math.max(most, held());
      await sleep(20);
    }
  })();
  const until = from + PATIENCE * 1000;
  let left = Infinity;
  while (Date.now() < until && (await stack.crashes("app")) < KILLS) {
    left = (await missing("events")).length + (await missing("logs")).length;
    if (!left) break;
    await sleep(1000);
  }
  const passed = Math.round((Date.now() - from) / 1000);
  // New ones, also of the kind whose log was full.
  const fresh = left ? undefined : Date.now();
  if (fresh !== undefined) {
    await stack.ready("app", 120).catch(() => undefined);
    for (const of of ["events", "logs"] as const) await send(of, 10, 200, fresh + 120_000);
    if (known.events.size + known.logs.size) for (let n = 0; n < 240 && (await missing("events")).length + (await missing("logs")).length; n++) await sleep(500);
  }
  // Late doubles.
  await sleep(10_000);
  isOver = true;
  await watch;
  const ended = await stack.crashes("app");
  say("the new version", `${left ? `after ${passed} s ${left} acknowledged ones are still missing` : `everything acknowledged is stored after ${passed} s`}, killed ${ended} times, at most ${most.toFixed(0)} MB`);
  if (left || ended) problems.push(`rescue: the new version does not get past it: ${left} missing, killed ${ended} times`);

  for (const of of ["events", "logs"] as const) {
    const all = await stored(of);
    const lost = (await missing(of)).length;
    const doubled = all.length - new Set(all).size;
    const strange = all.filter((id) => !known[of].has(id) && !open[of].has(id)).length;
    const unanswered = all.filter((id) => open[of].has(id)).length;
    say(`${of} at the end`, `${known[of].size} acknowledged, ${lost} missing, ${doubled} doubled, ${unanswered} of ${open[of].size} without an answer are there too, ${strange} nobody sent`);
    if (lost || doubled || strange) problems.push(`rescue: ${of}: ${lost} missing, ${doubled} doubled, ${strange} nobody sent`);
  }
  // What a member sees, and not only what is in the tables.
  const asked = await client.send({
    method: "POST", path: `/api/environments/${team}/query/`, headers: { ...world.key, "content-type": "application/json" },
    body: JSON.stringify({ query: { kind: "HogQLQuery", query: `SELECT count(), uniqExact(uuid) FROM events WHERE event = 'rescue ${mark}'` }, refresh: "force_blocking" }),
  });
  const [count, different] = asked.status === 200 ? (JSON.parse(asked.text) as { results: number[][] }).results[0]! : [-1, -2];
  say("events in a query", `${count}, ${different} different (${asked.status})`);
  if (count !== different || count < known.events.size) problems.push(`rescue: a query sees ${count} events, ${different} different, of ${known.events.size}`);
  // The upload itself was acknowledged too. How it is kept is up to the fix.
  const itself = kind === "events"
    ? await rows(`SELECT count(), uniqExact(uuid) FROM analytics.events FINAL WHERE team_id = ${team} AND event = 'stuck ${mark}'`)
    : await rows(`SELECT count(), count() FROM analytics.logs WHERE team_id = ${team} AND body = 'stuck ${mark}'`);
  say("the upload itself, stored and different", `${itself[0]?.replace("\t", " / ")} of ${kind === "events" ? poison.length : 1}`);

  // Once more, since what it got past must not come back.
  await stack.restart("app");
  await stack.ready("app", 120).catch(() => problems.push("rescue: the new version does not start again"));
  await send("events", 10, 200, soon());
  await send("logs", 10, 200, soon());
  let after = 1;
  for (let n = 0; n < 120 && after; n++, await sleep(500)) after = (await missing("events")).length + (await missing("logs")).length;
  say("after another restart", after ? `${after} are missing` : "new events and logs are stored");
  if (after) problems.push(`rescue: after another restart ${after} are missing`);
  return { problems, facts };
}
