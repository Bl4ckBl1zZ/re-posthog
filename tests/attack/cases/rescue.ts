// The rescue of a server that an upload has stopped: an older version takes the upload and is killed again after each start.
// A new version then starts on the same data, with the same memory. It has to get past the upload, and everything that was
// acknowledged before and after it has to be there once. With RESCUE_KIND=page the old version stays, and is helped with the
// commands of docs/operations.md, word for word. Runs only with RESCUE_IMAGE, the new version; `--image` is the old one.
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { gzipSync } from "node:zlib";
import type { Case, Setting } from "../case.ts";
import { withKey } from "../world.ts";

export default { name: "rescue", run } satisfies Case;

const KB = 1000;
/** Acknowledged after the upload, all of which the new version finds behind it. Refusals of a full log have their own tests. */
const AFTER = 60_000 * KB;
const BEFORE = 1000;
/** Kills after which the old version counts as stuck. */
const KILLS = 3;
/** For sending after the upload, and then for the new version, in seconds. */
const [SENDING, PATIENCE] = [240, 240];

type Kind = "events" | "logs";

async function run({ stack, client, world }: Setting) {
  const image = process.env.RESCUE_IMAGE;
  if (!image) return { problems: [], facts: [["rescue", "not run: there is no RESCUE_IMAGE"]] as [string, string][] };
  const kind: Kind = process.env.RESCUE_KIND === "logs" ? "logs" : "events";
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const isPage = process.env.RESCUE_KIND === "page";
  const say = (name: string, text: string) => {
    facts.push([`rescue (${isPage ? "page" : kind}): ${name}`, text]);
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
  const upload = (which: Kind, ids: string[], bytes: number): [string, Buffer] => {
    // Text that cannot be packed, so that the log grows.
    const text = () => randomBytes(Math.ceil(bytes / 2)).toString("hex");
    if (which === "events") return ["/batch/", gzipSync(JSON.stringify({ api_key: token, batch: ids.map((uuid) => ({ event: `rescue ${mark}`, uuid, distinct_id: `rescue-${mark}`, timestamp: new Date().toISOString(), properties: { text: text() } })) }))];
    const time = `${Date.now()}000001`;
    return ["/i/v1/logs", gzipSync(JSON.stringify({ resourceLogs: [{ resource: { attributes: [{ key: "service.name", value: { stringValue: `rescue-${mark}` } }] }, scopeLogs: [{ logRecords: ids.map((id) => ({ timeUnixNano: time, severityText: "INFO", body: { stringValue: `${id} ${text()}` } })) }] }] }))];
  };
  /** Sends the same again until there is an answer, as an SDK does. Its status, or 0 at the end. */
  const send = async (which: Kind, many: number, bytes: number, end: number, isEnough = () => false) => {
    const ids = Array.from({ length: many }, () => randomUUID());
    const [path, body] = upload(which, ids, bytes);
    ids.forEach((id) => open[which].add(id));
    while (Date.now() < end) {
      const { status } = await client.send({ method: "POST", path, headers, body });
      if (status === 200) {
        ids.forEach((id) => (open[which].delete(id), known[which].add(id)));
        return 200;
      }
      if (isEnough()) return status;
      await sleep(100);
    }
    return 0;
  };
  const stored = async (which: Kind) => which === "events"
    ? rows(`SELECT toString(uuid) FROM analytics.events FINAL WHERE team_id = ${team} AND event = 'rescue ${mark}'`)
    : (await rows(`SELECT substring(body, 1, 36) FROM analytics.logs WHERE team_id = ${team} AND service_name = 'rescue-${mark}'`));
  const missing = async (which: Kind) => {
    const there = new Set(await stored(which));
    return [...known[which]].filter((id) => !there.has(id));
  };

  const allMissing = async () => (await missing("events")).length + (await missing("logs")).length;
  const soon = () => Date.now() + 60_000;
  for (let n = 0; n < BEFORE; n += 100) for (const which of ["events", "logs"] as const) await send(which, 100, 200, soon());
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
    ? ["/batch/", `{"api_key":"${token}","batch":[${poison.map((uuid, n) => `{"event":"stuck ${mark}","uuid":"${uuid}","distinct_id":"stuck-${mark}-${n}","properties":{"n":${n},"$set":{"a":[${tiny}]}}}`).join(",")}]}`]
    : ["/i/v1/logs", `{"resourceLogs":[{"resource":{"attributes":[${attribute("service.name", "x".repeat(400 * KB))}]},"scopeLogs":[{"logRecords":[{"timeUnixNano":"${Date.now()}000001","body":{"stringValue":"stuck ${mark}"},"attributes":[${many(5000, (n) => attribute(`k${n}`, "v"))}]}]}]}]}`];
  const crashes = await stack.crashes("app");
  const answer = await client.send({ method: "POST", path, headers, body: gzipSync(text) });
  say("the upload", `answered with ${answer.status}`);
  if (answer.status !== 200) return { problems: [`rescue: the old version did not take the upload: ${answer.status} ${answer.text.slice(0, 200)}`], facts };

  if (isPage) {
    await page();
    return { problems, facts };
  }

  // While it is killed again and again it takes more in between.
  const start = Date.now();
  const end = start + SENDING * 1000;
  const size = 100 * KB;
  const other: Kind = kind === "events" ? "logs" : "events";
  const isEnough = () => (known[kind].size - BEFORE) * size >= AFTER;
  await Promise.all([
    ...Array.from({ length: 3 }, async () => {
      while (!isEnough() && Date.now() < end) await send(kind, 10, size, end, isEnough);
    }),
    (async () => {
      while (!isEnough() && Date.now() < end) {
        await send(other, 10, 200, end, isEnough);
        await sleep(500);
      }
    })(),
  ]);
  while ((await stack.crashes("app")) - crashes < KILLS && Date.now() < end) await sleep(1000);
  const kills = (await stack.crashes("app")) - crashes;
  say("the old version", `killed ${kills} times in ${Math.round((Date.now() - start) / 1000)} s; acknowledged after the upload: ${known.events.size - BEFORE} events, ${known.logs.size - BEFORE} logs; without an answer: ${open.events.size} events, ${open.logs.size} logs`);
  if (kills < KILLS) return { problems: ["rescue: the old version is not stuck, so this shows nothing"], facts };
  if (!isEnough()) say("less than planned", `${(known[kind].size - BEFORE) * size / 1e6} of ${AFTER / 1e6} MB were acknowledged after the upload`);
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
  // New ones of both kinds.
  const fresh = left ? undefined : Date.now();
  if (fresh !== undefined) {
    await stack.ready("app", 120).catch(() => undefined);
    for (const which of ["events", "logs"] as const) await send(which, 10, 200, fresh + 120_000);
    if (known.events.size + known.logs.size) for (let n = 0; n < 240 && (await missing("events")).length + (await missing("logs")).length; n++) await sleep(500);
  }
  // Late doubles.
  await sleep(10_000);
  isOver = true;
  await watch;
  const ended = await stack.crashes("app");
  say("the new version", `${left ? `after ${passed} s ${left} acknowledged ones are still missing` : `everything acknowledged is stored after ${passed} s`}, killed ${ended} times, at most ${most.toFixed(0)} MB`);
  if (left || ended) problems.push(`rescue: the new version does not get past it: ${left} missing, killed ${ended} times`);

  for (const which of ["events", "logs"] as const) {
    const all = await stored(which);
    const lost = (await missing(which)).length;
    const doubled = all.length - new Set(all).size;
    const strange = all.filter((id) => !known[which].has(id) && !open[which].has(id)).length;
    const unanswered = all.filter((id) => open[which].has(id)).length;
    say(`${which} at the end`, `${known[which].size} acknowledged, ${lost} missing, ${doubled} doubled, ${unanswered} of ${open[which].size} without an answer are there too, ${strange} nobody sent`);
    if (lost || doubled || strange) problems.push(`rescue: ${which}: ${lost} missing, ${doubled} doubled, ${strange} nobody sent`);
  }
  // What a member sees, and not only what is in the tables.
  const asked = await client.send({
    method: "POST", path: `/api/environments/${team}/query/`, headers: { ...world.key, "content-type": "application/json" },
    body: JSON.stringify({ query: { kind: "HogQLQuery", query: `SELECT count(), uniqExact(uuid) FROM events WHERE event = 'rescue ${mark}'` }, refresh: "force_blocking" }),
  });
  const [count, different] = asked.status === 200 ? (JSON.parse(asked.text) as { results: number[][] }).results[0]! : [-1, -2];
  say("events in a query", `${count}, ${different} different (${asked.status})`);
  if (count !== different || count < known.events.size) problems.push(`rescue: a query sees ${count} events, ${different} different, of ${known.events.size}`);
  // The upload itself was acknowledged too: all of it is there once and unchanged. Only the change of the person may be
  // left out, and then with a warning.
  if (kind === "events") {
    const hash = (text: string) => createHash("sha256").update(text).digest("hex").toUpperCase();
    const list = `[${tiny}]`;
    const itself = (await rows(`SELECT toString(uuid), distinct_id, JSONExtractInt(properties, 'n'), hex(SHA256(JSONExtractRaw(properties, '$set', 'a'))), length(properties) FROM analytics.events FINAL WHERE team_id = ${team} AND event = 'stuck ${mark}'`)).map((row) => row.split("\t"));
    const once = poison.filter((uuid) => itself.filter((row) => row[0] === uuid).length === 1).length;
    const same = poison.filter((uuid, n) => itself.some((row) => row[0] === uuid && row[1] === `stuck-${mark}-${n}` && row[2] === String(n) && row[3] === hash(list))).length;
    say("the events of the upload", `${itself.length} stored, ${once} of ${poison.length} exactly once, ${same} unchanged; properties of ${itself.map((row) => row[4]).join(", ")} bytes, sent ${list.length}`);
    if (itself.length !== poison.length || once !== poison.length || same !== poison.length) problems.push(`rescue: of the ${poison.length} events of the upload ${once} are stored exactly once and ${same} unchanged, ${itself.length} in all`);
    const people = (await stack.sql(`SELECT count(*), count(*) FILTER (WHERE p.properties::jsonb ? 'a') FROM person_distinct_ids d JOIN persons p ON p.id = d.person_id WHERE d.team_id = ${team} AND d.distinct_id LIKE 'stuck-${mark}-%'`)).trim();
    const [persons, changed] = people.split("|").map(Number);
    const warnings = (await stack.sql(`SELECT type, count FROM ingestion_warnings WHERE team_id = ${team}`)).split("\n").filter(Boolean);
    say("their persons", `${persons} there, ${changed} with the change; warnings: ${warnings.join(", ") || "none"}`);
    if (persons !== poison.length) problems.push(`rescue: ${persons} of ${poison.length} persons of the upload are there`);
    if (changed !== poison.length && !warnings.length) problems.push(`rescue: ${changed} of ${poison.length} persons have the change, and no warning says so`);
  } else {
    const itself = (await rows(`SELECT length(service_name), length(attributes), countEqual(mapValues(attributes), 'v') FROM analytics.logs WHERE team_id = ${team} AND body = 'stuck ${mark}'`)).map((row) => row.split("\t"));
    say("the log of the upload", `${itself.length} stored; service name of ${itself[0]?.[0]} bytes, ${itself[0]?.[1]} attributes, ${itself[0]?.[2]} with their value`);
    if (itself.length !== 1 || Number(itself[0]![0]) !== 400 * KB || Number(itself[0]![2]) !== 5000) problems.push(`rescue: the log of the upload is stored ${itself.length} times, with a service name of ${itself[0]?.[0]} bytes and ${itself[0]?.[2]} of 5000 attributes`);
    return { problems, facts };
  }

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

  /** The section about an app that is killed again and again. Its other way, APP_MEMORY and `install`, is not in here. */
  async function page() {
    const section = readFileSync("docs/operations.md", "utf8").split("\n## ").find((it) => it.startsWith("The app restarts again and again"));
    const blocks = [...(section ?? "").matchAll(/(?:^ {4}.*\n?)+/gm)].map((match) => match[0].replace(/^ {4}/gm, ""));
    const signs = ["event=oom", "--memory 3g", "--memory 768m", "log accept"];
    if (blocks.length !== signs.length || signs.some((sign, n) => !blocks[n]!.includes(sign))) {
      problems.push("rescue: the page has other commands than this test knows, so none was tried");
      return;
    }
    const app = "app=$(docker compose ps -aq app)\n";
    /** As written. Whether it ended well, and what it said. */
    const type = async (name: string, commands: string) => {
      try {
        const text = await stack.typed(commands);
        say(`page, ${name}`, `ended well: ${text.trim().replaceAll("\n", " / ").slice(0, 300)}`);
        return text;
      } catch (error) {
        say(`page, ${name}`, `failed: ${String(error).replaceAll("\n", " / ").slice(0, 500)}`);
        problems.push(`rescue: the commands of the page for "${name}" fail`);
        return "";
      }
    };
    const stuckSince = async (before: number) => {
      // Some more that are acknowledged behind the upload.
      for (const which of ["events", "logs"] as const) await send(which, 10, 200, soon());
      for (let n = 0; n < 150 && (await stack.crashes("app")) - before < KILLS; n++) await sleep(1000);
      const kills = (await stack.crashes("app")) - before;
      say("the old version", `killed ${kills} times, ${await allMissing()} acknowledged ones are not stored`);
      if (kills < KILLS) problems.push("rescue: the old version is not stuck, so the page is not shown");
      return kills >= KILLS;
    };
    const arrive = async (seconds: number) => {
      const start = Date.now();
      let left = await allMissing();
      while (left && Date.now() - start < seconds * 1000) {
        await sleep(1000);
        left = await allMissing();
      }
      return { left, seconds: Math.round((Date.now() - start) / 1000) };
    };

    if (!(await stuckSince(crashes))) return;
    const cause = await type("the cause", blocks[0]!);
    if (!/^[1-9]\d* restarts/m.test(cause) || !/ oom /.test(cause)) problems.push("rescue: the commands for the cause do not show restarts and a lack of memory");

    await type("more memory", app + blocks[1]!);
    const more = await arrive(120);
    const itself = (await rows(`SELECT count(), uniqExact(uuid) FROM analytics.events FINAL WHERE team_id = ${team} AND event = 'stuck ${mark}'`))[0];
    say("with 3 GB", `${more.left} acknowledged ones are missing after ${more.seconds} s; of the upload ${itself?.replace("\t", " stored, different ")} of ${poison.length}`);
    if (more.left || itself !== `${poison.length}\t${poison.length}`) problems.push("rescue: with the memory that the page says not everything gets stored");
    const before = await stack.crashes("app");
    await type("back", app + blocks[2]!);
    for (const which of ["events", "logs"] as const) await send(which, 10, 200, soon());
    const back = await arrive(60);
    const killed = (await stack.crashes("app")) - before;
    say("back at 768 MB", `${back.left} new ones are missing after ${back.seconds} s, killed ${killed} times`);
    if (back.left || killed) problems.push(`rescue: after going back to 768 MB ${back.left} are missing, killed ${killed} times`);

    // Stuck once more, for the last resort.
    const again = poison.reduce((body, uuid) => body.replace(uuid, randomUUID()), text);
    const second = await stack.crashes("app");
    const taken = await client.send({ method: "POST", path, headers, body: gzipSync(again) });
    if (taken.status !== 200) {
      problems.push(`rescue: the upload was not taken a second time: ${taken.status}`);
      return;
    }
    if (!(await stuckSince(second))) return;
    const there = { events: new Set(await stored("events")), logs: new Set(await stored("logs")) };
    await type("the last resort", app + blocks[3]!);
    await stack.ready("app", 120).catch(() => problems.push("rescue: the app is not ready after the last resort"));
    const says = /THE LOG IS MISSING/.test(await stack.logs("app", 20_000));
    const kept = await stack.typed(`${app}docker run --rm --user 65532:65532 --volumes-from $app --entrypoint ls "$(docker inspect -f '{{.Image}}' "$(docker compose ps -q postgres)")" /data/log-stuck`).then((text) => text.trim().split("\n").filter(Boolean).length, () => 0);
    const lost = await allMissing();
    for (const which of ["events", "logs"] as const) {
      // This way loses what was not stored, as the page says. Only the rest counts from here.
      known[which] = new Set([...known[which]].filter((id) => there[which].has(id)));
      await send(which, 10, 200, soon());
    }
    const last = await arrive(60);
    say("after the last resort", `${lost} acknowledged ones are lost, as the page says; the app ${says ? "said" : "did not say"} THE LOG IS MISSING; ${kept} files in log-stuck; of those stored before and of new ones ${last.left} are missing after ${last.seconds} s`);
    if (last.left || !says || !kept) problems.push("rescue: the last resort does not work as the page says");
  }
}
