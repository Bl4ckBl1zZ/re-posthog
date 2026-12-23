// Bodies that are small when sent and large once they are read: millions of values of two or a few bytes. Each alone, then
// ten at once. What the app counts for them has to be what they take, and ordinary uploads have to get in.
import { setTimeout as sleep } from "node:timers/promises";
import { gzipSync } from "node:zlib";
import type { Case, Setting } from "../case.ts";
import { Client } from "../client.ts";
import { withKey } from "../world.ts";

export default { name: "dense", run } satisfies Case;

/** The app has 768 MB. */
const MOST_MB = 600;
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
  const send = async (path: string, plain: Buffer | string, body: Buffer, times: number, wait: number) => {
    const type = typeof plain === "string" ? "application/json" : "application/x-protobuf";
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    let [most, isOver] = [from, false];
    const watch = (async () => {
      while (!isOver) {
        most = Math.max(most, stack.heldMb("app").all);
        await sleep(20);
      }
    })();
    const key = path.startsWith("/i/v") && !path.startsWith("/i/v0/e") ? withKey(token) : {};
    const answers = await Promise.all(Array.from({ length: times }, () => client.send({ method: "POST", path, headers: { ...key, "content-type": type, "content-encoding": "gzip" }, body })));
    // What is stored is read once more.
    await sleep(wait);
    isOver = true;
    await watch;
    const ended = (await stack.crashes("app")) - before;
    if (ended) await stack.ready("app", 60);
    return { ended, most, from, statuses: answers.map(({ status }) => status), text: answers[0]!.text };
  };
  for (const [path, what, plain] of ordinary(token)) {
    const body = gzipSync(plain);
    for (const times of [1, 4]) {
      const { most, statuses, text } = await send(path, plain, body, times, 1500);
      // More at once may have to come again, but none is given up.
      const fine = times === 1 ? statuses.every((status) => status === 200) : statuses.every((status) => status === 200 || status === 503);
      const told = `ordinary, ${times} at once: ${statuses.join(" ")}, ${most.toFixed(0)} MB`;
      if (!fine) problems.push(`dense: ${path}, ${what}: ${told} ${text.slice(0, 100)}`);
      facts.push([`${path}: ${what}`, told]);
      console.log(facts.at(-1)!.join(": "));
    }
  }
  for (const [path, what, make] of bodies(token)) {
    const plain = make();
    const body = gzipSync(plain, { level: 9 });
    const told: string[] = [];
    for (const times of quick ? [10] : [1, 2, 10]) {
      const { ended, from, most, statuses } = await send(path, plain, body, times, times === 1 ? 1500 : 3000);
      told.push(`${times} at once: ${from.toFixed(0)} → ${most.toFixed(0)} MB, ${[...new Set(statuses)].join(" ")}${ended ? ", THE APP ENDED" : ""}`);
      if (ended || most > MOST_MB) problems.push(`dense: ${path}, ${what}: ${told.at(-1)}`);
    }
    facts.push([`${path}: ${what}`, `sent ${(body.length / 1000).toFixed(1)} KB, unpacked ${(Buffer.byteLength(plain) / 1e6).toFixed(1)} MB; ${told.join("; ")}`]);
    console.log(facts.at(-1)!.join(": "));
  }
  client.close();
  return { problems, facts };
}
