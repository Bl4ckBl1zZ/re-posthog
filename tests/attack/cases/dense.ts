// Bodies that are small when sent and large once they are read: millions of values of two or a few bytes. Each alone, then
// ten at once. What the app counts for them has to be what they take, and ordinary uploads have to get in.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { brotliCompressSync, gzipSync, zstdCompressSync } from "node:zlib";
import type { Case, Setting } from "../case.ts";
import { Client } from "../client.ts";
import { withKey } from "../world.ts";

export default { name: "dense", run } satisfies Case;

/** The app has 768 MB. */
const MOST_MB = 600;
const UNREAD = -1;
const varint = (value: number): number[] => (value < 128 ? [value] : [(value & 127) | 128, ...varint(value >>> 7)]);
const field = (tag: number, inner: Buffer) => Buffer.concat([Buffer.from([(tag << 3) | 2, ...varint(inner.length)]), inner]);
const many = (item: number[], bytes: number) => Buffer.alloc(bytes - (bytes % item.length), Buffer.from(item));
const list = (item: string, bytes: number) => new Array(Math.floor(bytes / (item.length + 1))).fill(item).join(",");
const [ONE, HALF, MB15, MB24] = [990_000, 4_000_000, 15_000_000, 24_000_000];
/** Small values, and small objects, which take most. */
const SMALL = ["0", "{}", '{"":0}'];

function bodies(token: string): [path: string, what: string, body: () => Buffer | string][] {
  const event = (properties: string, name = "a") => `{"event":"${name}","distinct_id":"dense","properties":${properties}}`;
  const batch = (events: string) => `{"api_key":"${token}","batch":[${events}]}`;
  const spans = (rows: string) => `{"resourceSpans":[{"scopeSpans":[{"spans":[${rows}]}]}]}`;
  const logs = (rows: string) => `{"resourceLogs":[{"scopeLogs":[{"logRecords":[${rows}]}]}]}`;
  const time = `${Date.now()}000001`;
  const start = Buffer.alloc(9);
  start[0] = (7 << 3) | 1;
  start.writeBigUInt64LE(BigInt(time), 1);
  const rows = (inner: Buffer) => field(1, field(2, inner));
  const span = (inner: Buffer) => rows(field(2, Buffer.concat([start, inner])));
  const [traces, records, ai] = ["/i/v1/traces", "/i/v1/logs", "/i/v0/ai/otel/v1/traces"];
  const snapshot = (data: string) => `[{"event":"$snapshot","properties":{"token":"${token}","distinct_id":"d","$session_id":"dense-session","$window_id":"w","$snapshot_data":[${data}]}}]`;
  const flags = (properties: string) => `{"token":"${token}","distinct_id":"d","person_properties":{"a":[${properties}]}}`;
  const found: [string, string, () => Buffer | string][] = [];
  for (const small of SMALL) {
    found.push(
      ["/batch", `events ${small}`, () => batch(list(small, MB24))],
      ["/capture", `an array of ${small}`, () => `[${list(small, MB24)}]`],
      ["/batch", `20 events with 1 MB of ${small}`, () => batch(new Array(20).fill(event(`{"a":[${list(small, ONE - 5000)}]}`)).join(","))],
      ["/i/v0/e", `an event with 1 MB of ${small}`, () => batch(event(`{"a":[${list(small, ONE - 5000)}]}`))],
      ["/i/v0/e", `heatmaps of ${small}`, () => batch(event(`{"$heatmap_data":{"http://a":[${list(small, ONE - 5000)}]}}`))],
      ["/i/v0/e", `an answer to a survey of ${small}`, () => batch(event(`{"$survey_id":"x","$survey_response":[${list(small, ONE - 5000)}]}`, "survey sent"))],
      ["/i/v0/e", `exceptions ${small}`, () => batch(event(`{"$exception_list":[${list(small, ONE - 5000)}]}`, "$exception"))],
      ["/i/v0/e", `an exception with frames ${small}`, () => batch(event(`{"$exception_list":[{"type":"a","value":"b","stacktrace":{"type":"raw","frames":[${list(small, ONE - 5000)}]}}]}`, "$exception"))],
      ["/s", `a recording with 100,000 of ${small}`, () => snapshot(list(small, 99_000 * (small.length + 1)))],
      ["/s", `a recording with one item of ${small}`, () => snapshot(`{"type":3,"timestamp":${Date.now()},"data":{"a":[${list(small, MB15)}]}}`)],
      ["/flags?v=2", `a property with ${small}`, () => flags(list(small, small.length === 1 ? 190_000 : small.length === 2 ? 290_000 : 230_000))],
      ["/flags?v=2", `a property with 4 MB of ${small}`, () => flags(list(small, HALF))],
      [traces, `spans ${small}`, () => spans(list(small, MB15))],
      [records, `logs ${small}`, () => logs(list(small, MB15))],
      [records, `a log with attributes ${small}`, () => logs(`{"timeUnixNano":"${time}","attributes":[${list(small, MB15)}]}`)],
      [ai, `spans ${small}`, () => spans(list(small, MB15))],
      [ai, `as many values as are allowed, ${small}`, () => spans(`{"attributes":[${list(small, small.length === 1 ? 590_000 : small.length === 2 ? 440_000 : 690_000)}]}`)],
    );
  }
  found.push(
    // A list in place of an object, with nothing in it.
    [traces, "spans []", () => spans(list("[]", MB15))],
    [records, "logs []", () => logs(list("[]", MB15))],
    [traces, "spans in lists only", () => `{"resourceSpans":[[null,[[null,[${list("{}", MB15)}]]]]]}`],
    [records, "a log with attributes []", () => logs(`{"timeUnixNano":"${time}","attributes":[${list("[]", MB15)}]}`)],
    [traces, "4 MB of empty spans", () => spans(list("{}", HALF))],
    [traces, "empty spans, protobuf", () => rows(many([0x12, 0], MB15))],
    [records, "empty logs, protobuf", () => rows(many([0x12, 0], MB15))],
    [traces, "empty attributes of one span, protobuf", () => span(many([0x4a, 0], MB15))],
    [traces, "1 MB of empty attributes of one span, protobuf", () => span(many([0x4a, 0], 1_000_000))],
    [traces, "empty events of one span, protobuf", () => span(many([0x5a, 0], MB15))],
    [records, "empty sources, protobuf", () => many([0x0a, 0], MB15)],
    [ai, "empty spans, protobuf", () => rows(many([0x12, 0], MB15))],
    [ai, "empty attributes, as many as are allowed, protobuf", () => span(many([0x4a, 0], 590_000))],
  );
  return found;
}

interface Packed {
  path: string;
  what: string;
  headers: Record<string, string>;
  body: Buffer | string;
  /** Bytes. */
  unpacked: number;
  /** The only right answer, besides 503. Without it, all but 400: a body that is refused before it is read proves nothing. */
  status?: number;
}

/** The same in other packings and on routes with a form of their own, and what a stranger can send to MCP. */
function others(token: string, world: Setting["world"]): Packed[] {
  const json = { "content-type": "application/json" };
  const own = { ...withKey(token), ...json };
  const packings: [string, (text: string) => Buffer][] = [["gzip", (text) => gzipSync(text, { level: 9 })], ["br", (text) => brotliCompressSync(text)], ["zstd", (text) => zstdCompressSync(text)]];
  const found: Packed[] = [];
  const event = (properties: string) =>
    `{"event":"a","uuid":"${randomUUID()}","distinct_id":"dense","timestamp":"${new Date().toISOString()}","properties":${properties}}`;
  const v1 = (events: string) => `{"created_at":"${new Date().toISOString()}","batch":[${events}]}`;
  const sdk = () => ({ ...own, "user-agent": "dense/1.0", "posthog-sdk-info": "dense/1.0", "posthog-attempt": "1", "posthog-request-id": randomUUID(), "posthog-request-timestamp": new Date().toISOString() });
  const spans = `{"resourceSpans":[{"scopeSpans":[{"spans":[${list("{}", MB15)}]}]}]}`;
  const logs = `{"resourceLogs":[{"scopeLogs":[{"logRecords":[${list("{}", MB15)}]}]}]}`;
  const events: [string, string][] = SMALL.flatMap((small): [string, string][] => [
    [`events ${small}`, v1(list(small, 48_000_000))],
    [`20 events with 1 MB of ${small}`, v1(Array.from({ length: 20 }, () => event(`{"a":[${list(small, ONE - 5000)}]}`)).join(","))],
  ]);
  // A number is no event, which is only known once all is unpacked.
  for (const [name, pack] of packings) {
    const packed = { "content-encoding": name };
    for (const [what, text] of events) found.push({ path: "/i/v1/analytics/events", what: `${what}, ${name}`, headers: { ...sdk(), ...packed }, body: pack(text), unpacked: text.length, ...(what === "events 0" && { status: 400 }) });
    if (name === "gzip") continue;
    for (const [path, text] of [["/i/v1/traces", spans], ["/i/v1/logs", logs], ["/i/v0/ai/otel/v1/traces", spans]] as const) {
      found.push({ path, what: `empty rows, ${name}`, headers: { ...own, ...packed }, body: pack(text), unpacked: text.length });
    }
  }
  const [batch, body] = [`{"api_key":"${token}","batch":[${list("{}", 14_000_000)}]}`, `[${list("{}", MB24)}]`];
  const base64 = (bytes: Buffer | string) => Buffer.from(bytes).toString("base64");
  const form = { "content-type": "application/x-www-form-urlencoded" };
  found.push(
    { path: "/e?compression=base64", what: "events {}, base64", headers: form, body: `data=${encodeURIComponent(base64(batch))}`, unpacked: batch.length },
    { path: "/e", what: "events {}, gzip in base64", headers: { "content-type": "text/plain" }, body: base64(gzipSync(body)), unpacked: body.length },
    { path: "/e", what: "events {}, base64 in gzip", headers: json, body: gzipSync(base64(batch)), unpacked: base64(batch).length },
    { path: "/flags?v=2&compression=base64", what: 'a property with {"":0}, base64', headers: form, body: `data=${encodeURIComponent(base64(`{"token":"${token}","distinct_id":"d","person_properties":{"a":[${list('{"":0}', 230_000)}]}}`))}`, unpacked: 230_000 },
  );
  for (const small of SMALL) {
    const part = (name: string, text: string) => `--b\r\ncontent-disposition: form-data; name="${name}"\r\ncontent-type: application/json\r\n\r\n${text}\r\n`;
    const head = `{"event":"$ai_generation","distinct_id":"dense","uuid":"${randomUUID()}","timestamp":"${new Date().toISOString()}"}`;
    const text = `${part("event", head)}${part("event.properties", `{"$ai_model":"m","$ai_input":[${list(small, 11_000_000)}]}`)}--b--\r\n`;
    found.push({ path: "/i/v0/ai", what: `11 MB of ${small}`, headers: { ...withKey(token), "content-type": "multipart/form-data; boundary=b", "content-encoding": "gzip" }, body: gzipSync(text), unpacked: text.length });
  }
  const call = `{"jsonrpc":"2.0","id":1,"method":"ping","params":[${list('{"":0}', 1_000_000)}]}`;
  found.push(
    { path: "/mcp", what: "1 MB with a wrong key", headers: { ...withKey("phx_wrong"), ...json }, body: call, unpacked: call.length, status: 401 },
    { path: "/mcp", what: "1 MB with a key", headers: { ...world.key, ...json }, body: call, unpacked: call.length, status: 200 },
  );
  return found;
}

/** What exporters and SDKs send at most with their own settings. All of it has to be taken. */
function ordinary(token: string): [path: string, what: string, body: string][] {
  const time = `${Date.now()}000001`;
  const attributes = Array.from({ length: 20 }, (_, index) => `{"key":"http.request.header.${index}","value":{"stringValue":"value ${index}"}}`).join(",");
  const ids = '"traceId":"5b8efff798038103d269b633813fc60c","spanId":"eee19b7ec3c1b174"';
  const span = `{${ids},"name":"GET /orders","kind":2,"startTimeUnixNano":"${time}","endTimeUnixNano":"${time}","attributes":[${attributes}]}`;
  const log = `{${ids},"timeUnixNano":"${time}","severityText":"INFO","body":{"stringValue":"GET /orders took 12 ms"},"attributes":[${attributes}]}`;
  const source = '"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"dense"}}]}';
  const event = `{"event":"ordinary","distinct_id":"d","properties":{${Array.from({ length: 40 }, (_, index) => `"$property_${index}":"value ${index}"`).join(",")}}}`;
  return [
    // The collector sends 8,192 at once, the SDKs 512.
    ["/i/v1/traces", "8,192 spans with 20 attributes", `{"resourceSpans":[{${source},"scopeSpans":[{"spans":[${new Array(8192).fill(span).join(",")}]}]}]}`],
    ["/i/v1/logs", "8,192 logs with 20 attributes", `{"resourceLogs":[{${source},"scopeLogs":[{"logRecords":[${new Array(8192).fill(log).join(",")}]}]}]}`],
    ["/i/v0/ai/otel/v1/traces", "512 spans with 20 attributes", `{"resourceSpans":[{${source},"scopeSpans":[{"spans":[${new Array(512).fill(span).join(",")}]}]}]}`],
    ["/batch", "5,000 events with 40 properties", `{"api_key":"${token}","batch":[${new Array(5000).fill(event).join(",")}]}`],
  ];
}

async function run({ stack, world, quick }: Setting) {
  const token = world.team.token;
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const client = new Client(stack.directUrl, 20);
  const keyFor = (path: string) => (path.startsWith("/i/v") && !path.startsWith("/i/v0/e") ? withKey(token) : {});
  const measure = async (times: number, wait: number, ask: () => Promise<{ status: number; text: string }>) => {
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    let [most, isOver] = [from, false];
    const watch = (async () => {
      while (!isOver) {
        most = Math.max(most, stack.heldMb("app").all);
        await sleep(20);
      }
    })();
    const answers = await Promise.all(Array.from({ length: times }, ask));
    // What is stored is read once more.
    await sleep(wait);
    isOver = true;
    await watch;
    const ended = (await stack.crashes("app")) - before;
    if (ended) await stack.ready("app", 60);
    return { ended, most, from, statuses: answers.map(({ status }) => status), text: answers[0]!.text };
  };
  // Only some of them, by "path: what". The ordinary ones and the endless body are left out then.
  const only = process.env.DENSE_ONLY ? new RegExp(process.env.DENSE_ONLY) : undefined;
  for (const [path, what, plain] of only ? [] : ordinary(token)) {
    const body = gzipSync(plain);
    const headers = { ...keyFor(path), "content-type": "application/json", "content-encoding": "gzip" };
    for (const times of [1, 4]) {
      const { most, statuses, text } = await measure(times, 1500, () => client.send({ method: "POST", path, headers, body }));
      // More at once may have to come again, but none is given up.
      const fine = times === 1 ? statuses.every((status) => status === 200) : statuses.every((status) => status === 200 || status === 503);
      const told = `ordinary, ${times} at once: ${statuses.join(" ")}, ${most.toFixed(0)} MB`;
      if (!fine) problems.push(`dense: ${path}, ${what}: ${told} ${text.slice(0, 100)}`);
      facts.push([`${path}: ${what}`, told]);
      console.log(facts.at(-1)!.join(": "));
    }
  }
  const all = async (path: string, what: string, sent: number, unpacked: number, ask: () => Promise<{ status: number; text: string }>, right?: number) => {
    const told: string[] = [];
    for (const times of quick ? [10] : [1, 2, 10]) {
      const { ended, from, most, statuses, text } = await measure(times, times === 1 ? 1500 : 3000, ask);
      told.push(`${times} at once: ${from.toFixed(0)} → ${most.toFixed(0)} MB, ${[...new Set(statuses)].join(" ")}${ended ? ", THE APP ENDED" : ""}`);
      const wrong = right !== undefined && statuses.some((status) => (right === UNREAD ? status === 400 : status !== right && status !== 503));
      if (ended || most > MOST_MB || wrong) problems.push(`dense: ${path}, ${what}: ${told.at(-1)}${wrong ? ` ${text.slice(0, 100)}` : ""}`);
    }
    facts.push([`${path}: ${what}`, `sent ${(sent / 1000).toFixed(1)} KB, unpacked ${(unpacked / 1e6).toFixed(1)} MB; ${told.join("; ")}`]);
    console.log(facts.at(-1)!.join(": "));
  };
  for (const { path, what, headers, body, unpacked, status } of others(token, world)) {
    if (only && !only.test(`${path}: ${what}`)) continue;
    await all(path, what, body.length, unpacked, () => client.send({ method: "POST", path, headers, body }), status ?? UNREAD);
  }
  // The answer has to come while the body is still on its way.
  const head = `POST /mcp HTTP/1.1\r\nhost: a\r\nauthorization: Bearer phx_wrong\r\ncontent-type: application/json\r\ncontent-length: 1000000\r\n\r\n`;
  if (!only) await all("/mcp", "a wrong key and a body that never ends", head.length + 500_000, 500_000, async () => {
    const text = await client.raw([head + `{"a":[${"0,".repeat(250_000)}`], 10_000, 3000);
    return { status: Number(text.split(" ")[1] ?? 0), text };
  }, 401);
  for (const [path, what, make] of bodies(token)) {
    if (only && !only.test(`${path}: ${what}`)) continue;
    const plain = make();
    const body = gzipSync(plain, { level: 9 });
    const type = typeof plain === "string" ? "application/json" : "application/x-protobuf";
    const headers = { ...keyFor(path), "content-type": type, "content-encoding": "gzip" };
    await all(path, what, body.length, Buffer.byteLength(plain), () => client.send({ method: "POST", path, headers, body }));
  }
  client.close();
  return { problems, facts };
}
