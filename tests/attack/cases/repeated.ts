// One long value that is shared by many small ones: an upload is small and is taken, and the app copies the long value for
// each small one when it stores them. What is taken comes back after each start, so one such upload could end the app for ever.
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import http from "node:http";
import { setTimeout as sleep } from "node:timers/promises";
import { gzipSync } from "node:zlib";
import type { Case, Setting } from "../case.ts";
import { withKey } from "../world.ts";

export default { name: "repeated values", run } satisfies Case;

/** While one upload is stored. The app has 768 MB. */
const MOST_MB = 350;
/** Until ordinary uploads after it are there, in seconds. */
const PATIENCE = 45;
/** So often, and it is not going to get past it. */
const ENOUGH = 3;
const KB = 1000;

/** `kind` says which stream of the log it is in. */
type Upload = [what: string, path: string, body: () => string, times?: number];

function uploads(token: string): Upload[] {
  const long = (bytes: number) => "x".repeat(bytes);
  const many = (count: number, one: (number: number) => string) => Array.from({ length: count }, (_, number) => one(number)).join(",");
  const time = () => `${Date.now()}000001`;
  const text = (key: string, value: string) => `{"key":"${key}","value":{"stringValue":"${value}"}}`;
  const small = (count: number) => many(count, (number) => text(`k${number}`, "v"));
  const ids = '"traceId":"5b8efff798038103d269b633813fc60c","spanId":"eee19b7ec3c1b174"';
  const log = (attributes: string, body = "a") => `{"timeUnixNano":"${time()}","severityText":"INFO","body":{"stringValue":"${body}"},"attributes":[${attributes}]}`;
  const span = (attributes: string, name = "a", more = "") => `{${ids},"name":"${name}","kind":2,"startTimeUnixNano":"${time()}","endTimeUnixNano":"${time()}","attributes":[${attributes}]${more}}`;
  const source = (list: string, group: string, rows: string, resource: string, scope = "{}") =>
    `{"${list}":[{"resource":{"attributes":[${resource}]},"${group}":[{"scope":${scope},"${group === "scopeLogs" ? "logRecords" : "spans"}":[${rows}]}]}]}`;
  const logs = (rows: string, resource: string, scope?: string) => source("resourceLogs", "scopeLogs", rows, resource, scope);
  const spans = (rows: string, resource: string, scope?: string) => source("resourceSpans", "scopeSpans", rows, resource, scope);
  const service = (bytes: number) => text("service.name", long(bytes));
  const chat = text("gen_ai.operation.name", "chat");
  const scope = (bytes: number) => `{"name":"${long(bytes)}","attributes":[${text("scope", long(bytes))}]}`;
  const event = (name: string, properties: string, id = "repeated") =>
    `{"event":"${name}","uuid":"${randomUUID()}","distinct_id":"${id}","timestamp":"${new Date().toISOString()}","properties":{${properties}}}`;
  const batch = (events: string) => `{"api_key":"${token}","batch":[${events}]}`;
  const keys = (count: number) => many(count, (number) => `"k${number}":"v"`);
  const frames = (count: number, name = "f") => many(count, (number) => `{"platform":"web:javascript","filename":"${name}","function":"g${number}","lineno":${number},"colno":1,"in_app":true}`);
  const exception = (type: string, value: string, list: string) => `{"type":"${type}","value":"${value}","stacktrace":{"type":"raw","frames":[${list}]}}`;
  const person = `person-${randomUUID()}`;
  // Small objects take a hundred times their text in a tree. As many as fit into an event, and eight such events.
  const dense = (bytes = 740_000) => new Array(Math.floor(bytes / 7)).fill('{"":0}').join(",");
  const eight = (one: (number: number) => string) => batch(many(8, one));
  const [traces, records, ai] = ["/i/v1/traces", "/i/v1/logs", "/i/v0/ai/otel/v1/traces"];
  const found: Upload[] = [
    ["an ordinary event", "/batch", () => batch(event("a", '"a":1'))],
    ["8 events with small objects in $set", "/batch", () => eight((n) => event("a", `"$set":{"a":[${dense()}]}`, `${person}-${n}`))],
    ["an ordinary event after that", "/batch", () => batch(event("a", '"a":1'))],
    ["8 events with small objects in $set of one person", "/batch", () => eight(() => event("a", `"$set":{"a":[${dense()}]}`, `${person}-one`))],
    ["8 events with small objects in $set_once", "/batch", () => eight((n) => event("a", `"$set_once":{"a":[${dense()}]}`, `${person}-once-${n}`))],
    ["8 groups with small objects", "/batch", () => eight((n) => event("$groupidentify", `"$group_type":"company","$group_key":"g${n}","$group_set":{"a":[${dense()}]}`))],
    ["8 events with small objects in a property", "/batch", () => eight(() => event("a", `"a":[${dense()}]`))],
    ["8 clicks with small objects as elements", "/batch", () => eight(() => event("$autocapture", `"$event_type":"click","$elements":[${dense()}]`))],
    ["8 events with small objects for a destination", "/batch", () => eight(() => event("hooked", `"a":[${dense()}]`))],
    ["400 events of 31 KB of small objects for a destination", "/batch", () => batch(many(400, () => event("hooked", `"a":[${dense(31 * KB)}]`)))],
    ["a log whose text is JSON with 1,400,000 small objects", records, () => logs(`{"timeUnixNano":"${time()}","body":{"stringValue":${JSON.stringify(`{"a":[${dense(9_800_000)}],"level":"warn"}`)}},"attributes":[]}`, service(5))],
    ["8 calls of a flag with small objects", "/batch", () => eight(() => event("$feature_flag_called", `"$feature_flag":"a","$feature_flag_response":[${dense(240_000)}],"$feature_flag_payloads":[${dense(240_000)}],"$active_feature_flags":[${dense(240_000)}]`))],
    ["8 exceptions with small objects as list", "/batch", () => eight(() => event("$exception", `"$exception_list":[${dense()}]`))],
    ["8 exceptions with small objects as frames", "/batch", () => eight(() => event("$exception", `"$exception_list":[${exception("T", "v", dense())}]`))],
    ["8 exceptions with small objects as code variables", "/batch", () => eight(() => event("$exception", `"$exception_list":[${exception("T", "v", `{"platform":"python","filename":"a.py","function":"f","lineno":1,"in_app":true,"code_variables":{"a":[${dense()}]}}`)}]`))],
    ["8 heatmaps of small objects", "/batch", () => eight(() => event("$pageview", `"$session_id":"${randomUUID()}","$viewport_width":800,"$viewport_height":600,"$heatmap_data":{"https://a.example/":[${dense()}]}`))],
    ["8 answers to surveys of small objects", "/batch", () => eight(() => event("survey sent", `"$survey_id":"${randomUUID()}","$survey_response":[${dense()}]`))],
    ["8 AI events with small objects as input", "/batch", () => eight(() => event("$ai_generation", `"$ai_model":"m","$ai_trace_id":"t","$ai_input":[${dense()}]`))],
    ["an event name of 100 KB with 5,000 properties", "/batch", () => batch(event(long(100 * KB), keys(5000)))],
    ["20 events, each a name of 50 KB with 5,000 new properties", "/batch", () => batch(many(20, (one) => event(`${one}${long(50 * KB)}`, many(5000, (number) => `"n${one}_${number}":"v"`))))],
    ["2,000 events that share a name of 10 KB", "/batch", () => batch(many(2000, (number) => event(long(10 * KB), `"n":${number}`)))],
    ["a person with 800 KB, then 5,000 events", "/batch", () => batch(`${event("$identify", `"$set":{"a":"${long(800 * KB)}"}`, person)},${many(5000, (number) => event("a", `"n":${number}`, person))}`)],
    ...[1, 2, 4].map((times): Upload => [`5,000 events that set a property of 4 KB on one person, ${times} at once`, "/capture", () => batch(many(5000, (number) => event("a", `"$set":{"${randomUUID().slice(0, 8)}${number}":"${long(4 * KB)}"}`, person))), times]),
    ["a group with 800 KB, then 5,000 events", "/batch", () => batch(`${event("$groupidentify", `"$group_type":"company","$group_key":"g","$group_set":{"a":"${long(800 * KB)}"}`)},${many(5000, () => event("a", '"$groups":{"company":"g"}'))}`)],
    ["5,000 events of a session with a name of 4 KB", "/capture", () => batch(many(5000, (number) => event("$pageview", `"$session_id":"${long(4 * KB)}","n":${number}`)))],
    ["one address of 200 KB for 5,000 points of a heatmap", "/batch", () => batch(event("$pageview", `"$session_id":"${randomUUID()}","$viewport_width":800,"$viewport_height":600,"$heatmap_data":{"https://a.example/${long(200 * KB)}":[${many(5000, (number) => `{"x":0.5,"y":${number},"target_fixed":false,"type":"click"}`)}]}`))],
    ["an exception with a text of 300 KB and 2,000 frames", "/i/v0/e", () => batch(event("$exception", `"$exception_list":[${exception("T", long(300 * KB), frames(2000))}]`))],
    ["100 exceptions that share a long address of 5 KB", "/i/v0/e", () => batch(event("$exception", `"$exception_list":[${many(90, () => exception("T", "v", frames(1, `https://a.example/${long(5 * KB)}.js`)))}]`))],
    ["a span: service of 50 KB, 1,000 attributes", traces, () => spans(span(small(1000)), service(50 * KB))],
    ["a span: service of 400 KB, 5,000 attributes", traces, () => spans(span(small(5000)), service(400 * KB))],
    ["a span with a name of 400 KB and 5,000 attributes", traces, () => spans(span(small(5000), long(400 * KB)), service(5))],
    ["5,000 spans of a scope with 10 KB", traces, () => spans(many(5000, () => span("")), service(5), scope(10 * KB))],
    ["a span with 5,000 events, service of 400 KB", traces, () => spans(span("", "a", `,"events":[${many(5000, () => `{"timeUnixNano":"${time()}","name":"e"}`)}]`), service(400 * KB))],
    ["90 AI spans of a resource with 200 KB", ai, () => spans(many(90, () => span(chat)), `${service(5)},${text("a", long(200 * KB))}`)],
    ["an AI span with a service of 400 KB and 5,000 attributes", ai, () => spans(span(`${chat},${small(5000)}`), service(400 * KB))],
    ["90 AI spans of a scope with 200 KB", ai, () => spans(many(90, () => span(chat)), service(5), scope(200 * KB))],
    ["5,000 logs of a scope with 10 KB", records, () => logs(many(5000, () => log("")), service(5), scope(10 * KB))],
    ["a log with a text of 400 KB and 5,000 attributes", records, () => logs(log(small(5000), long(400 * KB)), service(5))],
    ["a log: 5,000 attributes of the resource, service of 400 KB", records, () => logs(log(""), `${service(400 * KB)},${small(5000)}`)],
    ["a log: service of 50 KB, 1,000 attributes", records, () => logs(log(small(1000)), service(50 * KB))],
    ["a log: service of 400 KB, 5,000 attributes", records, () => logs(log(small(5000)), service(400 * KB))],
  ];
  // Their deliveries can be tried again while others are measured.
  const isLast = ([what]: Upload) => Number(what.includes("for a destination"));
  return found.sort((a, b) => isLast(a) - isLast(b));
}

async function run({ stack, client, world, host, port }: Setting) {
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const token = world.team.token;
  const headers = { ...withKey(token), "content-type": "application/json" };
  const docker = (...parts: string[]) => execFileSync("docker", parts, { encoding: "utf8" }).trim();
  const only = new RegExp(process.env.REPEATED_ONLY ?? "");
  const held = () => {
    try {
      return stack.heldMb("app").all;
    } catch {
      return 0;
    }
  };
  const count = async (sql: string) => Number(await stack.clickhouse(`${sql} FORMAT TSV`));

  /** Ordinary events, logs and spans. Seconds until all are stored. */
  const goesOn = async (patience: number, crashes = Infinity) => {
    const mark = randomUUID();
    const time = `${Date.now()}000001`;
    const parts: [string, object][] = [
      ["/batch/", { api_key: token, batch: [{ event: "after", distinct_id: mark, uuid: randomUUID(), properties: {} }] }],
      ["/i/v1/logs", { resourceLogs: [{ scopeLogs: [{ logRecords: [{ timeUnixNano: time, body: { stringValue: mark } }] }] }] }],
      ["/i/v1/traces", { resourceSpans: [{ scopeSpans: [{ spans: [{ traceId: "5b8efff798038103d269b633813fc60c", spanId: "eee19b7ec3c1b174", name: mark, startTimeUnixNano: time, endTimeUnixNano: time }] }] }] }],
    ];
    const start = Date.now();
    const end = start + patience * 1000;
    for (const [path, body] of parts) {
      while ((await client.send({ method: "POST", path, headers, body: JSON.stringify(body) })).status !== 200) {
        if (Date.now() > end || (await stack.crashes("app")) >= crashes) return undefined;
        await sleep(300);
      }
    }
    const tables = [["events", "distinct_id"], ["logs", "body"], ["trace_spans", "name"]];
    while (Date.now() < end && (await stack.crashes("app")) < crashes) {
      const all = await Promise.all(tables.map(([table, column]) => count(`SELECT count() FROM analytics.${table} WHERE team_id = ${world.team.id} AND ${column} = '${mark}'`)));
      if (all.every((one) => one > 0)) return Math.round((Date.now() - start) / 1000);
      await sleep(300);
    }
    return undefined;
  };

  const first = await goesOn(PATIENCE);
  if (first === undefined) return { problems: ["repeated: ordinary uploads are not stored, so this shows nothing"], facts };
  // Its deliveries read the events once more.
  let delivered = 0;
  const receiver = http.createServer((request, response) => {
    request.resume();
    request.on("end", () => {
      delivered++;
      response.end("ok");
    });
  });
  await new Promise<void>((resolve, reject) => receiver.on("error", reject).listen(port, host, resolve));
  await stack.setApp({ ALLOWED_PRIVATE_HOSTS: host });
  const hook = await client.send({ method: "POST", path: `/api/projects/${world.team.id}/destinations`, headers: { ...world.key, "content-type": "application/json" },
    body: JSON.stringify({ name: "repeated", template_id: "webhook", enabled: true, inputs: { url: `http://${host}:${port}/`, method: "POST", body: { event: "{event}", person: "{person}" } }, filters: { events: [{ id: "hooked", name: "hooked", type: "events", order: 0 }] } }) });
  if (hook.status !== 201) problems.push(`repeated: no destination: ${hook.status} ${hook.text.slice(0, 200)}`);
  for (const [what, path, make, times = 1] of uploads(token).filter(([name]) => only.test(name))) {
    // Each on an empty disk.
    await stack.emptyApp();
    const plains = Array.from({ length: times }, make);
    const plain = plains[0]!;
    const bodies = plains.map((one) => gzipSync(one));
    const body = bodies[0]!;
    // Slow is not stuck: with several at once others may wait for minutes, and only an end of the app is final.
    const patience = times > 1 || what.includes("4 KB on one person") ? 300 : PATIENCE;
    const [from, before] = [held(), await stack.crashes("app")];
    let [most, isOver] = [from, false];
    const watch = (async () => {
      while (!isOver) {
        most = Math.max(most, held());
        await sleep(20);
      }
    })();
    const answers = await Promise.all(bodies.map((one) => client.send({ method: "POST", path, headers: { ...headers, "content-encoding": "gzip" }, body: one })));
    const { status, text } = answers.find((one) => one.status !== 200) ?? answers[0]!;
    delivered = 0;
    const after = await goesOn(patience, before + ENOUGH);
    const wanted = what.startsWith("400 events") ? 400 : what.includes("for a destination") ? 8 : 0;
    for (let n = 0; wanted && after !== undefined && delivered < wanted && n < 60; n++) await sleep(500);
    const ended = Math.max(0, (await stack.crashes("app")) - before);
    const stored = most;
    // What was taken is in the log on the disk, and nothing may be stuck there.
    let again: number | undefined;
    if (after !== undefined) {
      most = 0;
      await stack.restart("app");
      await stack.ready("app", 90).catch(() => undefined);
      again = await goesOn(patience, (await stack.crashes("app")) + ENOUGH);
    }
    const second = most;
    isOver = true;
    await watch;
    // Refused before it was taken shows nothing about what comes after.
    const told = `sent ${(body.length / KB).toFixed(0)} KB, unpacked ${(plain.length / KB).toFixed(0)} KB${times > 1 ? ` each, answers ${answers.map((one) => one.status).join(" ")}` : `, ${status}`}${status === 200 ? "" : ` ${text.slice(0, 80)}`}; ${from.toFixed(0)} → ${stored.toFixed(0)} MB, ended ${ended} times, ${wanted ? `${delivered} of ${wanted} delivered, ` : ""}others stored after ${after ?? `more than ${patience}`} s; after a restart ${after === undefined ? "not tried" : `${again ?? `more than ${patience}`} s, ${second.toFixed(0)} MB`}`;
    facts.push([`repeated: ${what}`, told]);
    console.log(facts.at(-1)!.join(": "));
    const isStuck = after === undefined || again === undefined;
    if (status === 0 || status >= 500 || ended || isStuck || Math.max(stored, second) > MOST_MB) problems.push(`repeated: ${path}, ${what}: ${told}`);
    if (after === undefined && process.env.REPEATED_GROW) {
      // Is more memory a way out for a server that has such an upload?
      const id = docker("ps", "-aq", "--filter", `name=${process.env.LANE ?? ""}`, "--filter", "label=com.docker.compose.service=app").split("\n")[0]!;
      for (const mb of [1024, 1536, 2048, 3072, 4096]) {
        docker("update", "--memory", `${mb}m`, "--memory-swap", `${mb}m`, id);
        await stack.restart("app");
        most = 0;
        let isDone = false;
        const look = (async () => { while (!isDone) { most = Math.max(most, held()); await sleep(20); } })();
        const past = await goesOn(60, (await stack.crashes("app")) + 2);
        isDone = true;
        await look;
        console.log(`repeated: ${what}: with ${mb} MB: ${past === undefined ? "still stuck" : `gets past it, others after ${past} s`}, ${most.toFixed(0)} MB`);
        if (past !== undefined) break;
      }
    }
  }
  receiver.closeAllConnections();
  receiver.close();
  return { problems, facts };
}
