// What is sent to each route. All of it is made here and synthetic.
import { brotliCompressSync, constants, gzipSync } from "node:zlib";
import type { Sent } from "./client.ts";
import type { Route, Routes } from "./routes.ts";

export interface Shape {
  name: string;
  make: () => Omit<Sent, "method">;
  /** Refused before it is read in some places, so that the connection may end without an answer. */
  mayHangUp?: boolean;
}

/** Below the limit of 2 MB that most routes have. */
const MOST = 1_900_000;
const json = { "content-type": "application/json" };
const once = <T>(make: () => T) => {
  let made: T | undefined;
  return () => (made ??= make());
};
const list = (item: string, bytes: number) => new Array(Math.floor(bytes / (item.length + 1))).fill(item).join(",");

const zeros = once(() => Buffer.from(`{"query":[${list("0", MOST)}]}`));
const deep = once(() => Buffer.from(`{"query":${"[".repeat(MOST / 2)}${"]".repeat(MOST / 2)}}`));
const keys = once(() => Buffer.from(`{${Array.from({ length: 150_000 }, (_, index) => `"k${index}":0`).join(",")}}`));
const large = once(() => Buffer.from(`{"query":"${"x".repeat(3_000_000)}"}`));
const manyZeros = once(() => Buffer.from(`{"query":[${list("0", 60_000_000)}]}`));
export const gzip = once(() => gzipSync(manyZeros(), { level: 1 }));
const brotli = once(() => brotliCompressSync(manyZeros(), { params: { [constants.BROTLI_PARAM_QUALITY]: 1 } }));

/** With each text and number of the good body changed. */
function changed(body: unknown, text: unknown, number: unknown): unknown {
  if (Array.isArray(body)) return body.map((item) => changed(item, text, number));
  if (typeof body === "object" && body !== null) return Object.fromEntries(Object.entries(body).map(([key, value]) => [key, changed(value, text, number)]));
  return typeof body === "string" ? text : typeof body === "number" ? number : body;
}

/** For numbers, dates, ids, lists and texts of a query string. */
const ODD = ["%00", "-1", "1e400", "'\"\\;--", "9223372036854775808", "2026-13-45", "%ff%fe", "[]", "{}", "NaN", "%F0%9F%A6%80", "a".repeat(3000)];

export function shapes(routes: Routes, route: Route, path: string, token: string): Shape[] {
  const with_ = (query: string) => `${path}${path.includes("?") ? "&" : "?"}${query}`;
  const all: Shape[] = [
    { name: "large headers", mayHangUp: true, make: () => ({ path, headers: Object.fromEntries(Array.from({ length: 90 }, (_, index) => [`x-${index}`, "h".repeat(4000)])) }) },
    { name: "long query string", mayHangUp: true, make: () => ({ path: with_(`q=${"a".repeat(60_000)}`) }) },
    { name: "many parameters", mayHangUp: true, make: () => ({ path: with_(Array.from({ length: 6000 }, (_, index) => `p${index}=1`).join("&")) }) },
    ...ODD.map((value, index) => ({
      name: `odd parameters ${index}`,
      make: () => ({ path: with_((route.parameters.length ? route.parameters : ["limit", "offset", "search"]).map((name) => `${name}=${value}`).join("&")) }),
    })),
    ...["%00", "%ff", "..%2f..%2fetc", "9".repeat(30), "x".repeat(5000), "-1", "'"].map((id, index) => ({
      name: `odd ids ${index}`,
      // Not the project, or nothing behind it is reached.
      make: () => ({ path: `${path.split("/").slice(0, 4).join("/")}/${route.path.split("/").slice(4).join("/").replace(/\{[^}]*\}/g, id)}` }),
    })),
  ];
  if (route.method === "GET") return [...all, { name: "good", make: () => ({ path }) }];
  const good = routes.example(route.body, "small");
  const body = (content: unknown) => ({ path, headers: json, body: JSON.stringify(content) });
  return [
    { name: "many small values", make: () => ({ path, headers: json, body: zeros() }) },
    { name: "deep", make: () => ({ path, headers: json, body: deep() }) },
    { name: "many keys", make: () => ({ path, headers: json, body: keys() }) },
    { name: "too large", mayHangUp: true, make: () => ({ path, headers: json, body: large() }) },
    { name: "gzip bomb", mayHangUp: true, make: () => ({ path, headers: { ...json, "content-encoding": "gzip" }, body: gzip() }) },
    { name: "brotli bomb", mayHangUp: true, make: () => ({ path, headers: { ...json, "content-encoding": "br" }, body: brotli() }) },
    { name: "long lists", make: () => body(routes.example(route.body, "lists")) },
    { name: "long texts", make: () => body(routes.example(route.body, "texts")) },
    { name: "deep fields", make: () => body(routes.example(route.body, "deep")) },
    { name: "NUL in texts", make: () => body(changed(good, "a\u0000b", 1)) },
    { name: "lone surrogates", make: () => body(changed(good, "\ud800", 1)) },
    { name: "large numbers", make: () => body(changed(good, "x", 9.3e18)) },
    { name: "other types", make: () => body(changed(good, 1, "x")) },
    { name: "negative numbers", make: () => body(changed(good, "", -1)) },
    { name: "good", make: () => body(good) },
    { name: "not JSON", make: () => ({ path, headers: json, body: Buffer.from([0x7b, 0x22, 0xff, 0xfe, 0x22]) }) },
    { name: "nothing", make: () => ({ path, headers: json, body: "" }) },
    { name: "plain text", make: () => ({ path, headers: { "content-type": "text/plain" }, body: JSON.stringify(good) }) },
    { name: "a form", make: () => ({ path, headers: { "content-type": "multipart/form-data; boundary=x" }, body: `--x\r\ncontent-disposition: form-data; name="a"\r\n\r\n${"a".repeat(1000)}` }) },
    ...special(route, path, token),
    ...all,
  ];
}

const EVENTS = ["/e", "/batch", "/capture", "/track", "/i/v0/e", "/i/v0/ai/batch"];

/** What the routes for everybody take, and still means much work. */
function special(route: Route, path: string, token: string): Shape[] {
  const event = (properties: string) => `{"event":"x","distinct_id":"attacker","properties":${properties}}`;
  const batch = (events: string) => `{"api_key":"${token}","batch":[${events}]}`;
  const made = (name: string, text: () => string, headers: Record<string, string> = {}): Shape[] => [
    { name, mayHangUp: true, make: () => ({ path, headers: { ...json, ...headers }, body: text() }) },
    { name: `${name}, gzip`, mayHangUp: true, make: () => ({ path, headers: { ...json, "content-encoding": "gzip", ...headers }, body: gzipSync(text(), { level: 1 }) }) },
  ];
  const bearer = { authorization: `Bearer ${token}` };
  const nested = (levels: number) => `${"[".repeat(levels)}${"]".repeat(levels)}`;
  if (EVENTS.includes(route.path)) {
    return [
      ...made("many small events", () => batch(list(event("{}"), 5_000_000))),
      ...made("an event with many properties", () => batch(event(`{${Array.from({ length: 60_000 }, (_, index) => `"p${index}":${index}`).join(",")}}`))),
      ...made("an event with small values", () => batch(event(`{"a":[${list("0", 900_000)}]}`))),
      ...made("a deep event", () => batch(event(`{"a":${nested(120)}}`))),
      ...made("strange exceptions", () => batch(`{"event":"$exception","distinct_id":"a","properties":{"$exception_list":[${list('{"type":"a","value":"b","stacktrace":{"type":"raw","frames":[{}]}}', 900_000)}]}}`)),
      ...made("many persons", () => batch(Array.from({ length: 2000 }, (_, index) => `{"event":"$identify","distinct_id":"p${index}","properties":{"$anon_distinct_id":"a${index}","$set":{"a${index}":1}}}`).join(","))),
    ];
  }
  if (route.path === "/s") {
    const snapshot = (data: string) => `[{"event":"$snapshot","properties":{"token":"${token}","distinct_id":"a","$session_id":"0197c5a0-0000-7000-8000-000000000001","$window_id":"w","$snapshot_data":[${data}]}}]`;
    return [
      ...made("many small snapshots", () => snapshot(list("{}", 5_000_000))),
      ...made("a deep snapshot", () => snapshot(`{"type":2,"timestamp":1,"data":${nested(200)}}`)),
    ];
  }
  if (route.path === "/flags" || route.path === "/decide") {
    const request = (more: string) => `{"token":"${token}","distinct_id":"a","person_properties":{${more}}}`;
    return [
      ...made("many properties", () => request(Array.from({ length: 90_000 }, (_, index) => `"p${index}":0`).join(","))),
      ...made("a long property", () => request(`"a":"${"x".repeat(MOST)}"`)),
      ...made("small values", () => request(`"a":[${list("0", 1_800_000)}]`)),
    ];
  }
  if (route.path.startsWith("/i/v0/ai/otel")) {
    const spans = (attributes: string, count = 1) =>
      `{"resourceSpans":[{"resource":{"attributes":[{"key":"a","value":{"stringValue":"${"x".repeat(1_000_000)}"}}]},"scopeSpans":[{"spans":[${list(`{"traceId":"0123456789abcdef0123456789abcdef","spanId":"0123456789abcdef","name":"x","attributes":[${attributes}]}`, 1)}${count > 1 ? `${`,{"traceId":"0123456789abcdef0123456789abcdef","spanId":"0123456789abcdef","name":"x","attributes":[${attributes}]}`.repeat(count - 1)}` : ""}]}]}]}`.replace('"spans":[,', '"spans":[');
    const chat = '{"key":"gen_ai.operation.name","value":{"stringValue":"chat"}}';
    const inside = JSON.stringify(`[${list("[0]", 3_000_000)}]`);
    return [
      ...made("many spans of one resource", () => spans("", 900), bearer),
      ...made("JSON inside of a text", () => spans(`${chat},{"key":"gen_ai.input.messages","value":{"stringValue":${inside}}}`), bearer),
    ];
  }
  if (/v1\/(logs|traces)$/.test(route.path)) {
    const attribute = `{"key":"a","value":{"stringValue":"${"x".repeat(100_000)}"}}`;
    return route.path.endsWith("logs")
      ? made("many rows of one source", () => `{"resourceLogs":[{"resource":{"attributes":[${attribute}]},"scopeLogs":[{"logRecords":[${list("{}", 900_000)}]}]}]}`, bearer)
      : made("many rows of one source", () => `{"resourceSpans":[{"resource":{"attributes":[${attribute}]},"scopeSpans":[{"spans":[${list("{}", 900_000)}]}]}]}`, bearer);
  }
  if (route.path === "/api/environments/{team_id}/query/") {
    const query = (name: string, kind: object): Shape => ({ name, make: () => ({ path, headers: json, body: JSON.stringify({ query: kind, refresh: "force_blocking" }) }) });
    const sql = (name: string, text: string) => query(name, { kind: "HogQLQuery", query: text });
    const series = Array.from({ length: 5000 }, () => ({ kind: "EventsNode", event: "$pageview" }));
    return [
      sql("SQL with many brackets", `SELECT ${"(".repeat(300_000)}1${")".repeat(300_000)}`),
      sql("SQL with a long sum", `SELECT ${"1+".repeat(400_000)}1`),
      sql("SQL with many columns", `SELECT ${list("1", 1_000_000)}`),
      sql("SQL with nested queries", `SELECT * FROM ${"(SELECT * FROM ".repeat(3000)}events${")".repeat(3000)}`),
      sql("a very long text as result", "SELECT repeat('x', 1000000000)"),
      sql("a very long list as result", "SELECT range(100000000)"),
      sql("very many rows", "SELECT number, repeat('x', 10000) FROM (SELECT arrayJoin(range(10000000)) AS number) LIMIT 50000"),
      sql("a large join", "SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a) AS x CROSS JOIN (SELECT arrayJoin(range(1000000)) AS b) AS y"),
      sql("a slow pattern", "SELECT match(repeat('a', 100000), '(a+)+$b') FROM events"),
      query("many series", { kind: "TrendsQuery", series }),
      query("a long time by the minute", { kind: "TrendsQuery", series: series.slice(0, 5), interval: "minute", dateRange: { date_from: "1970-01-01", date_to: "2099-01-01" } }),
      query("many steps", { kind: "FunnelsQuery", series: series.slice(0, 500) }),
      query("much retention", { kind: "RetentionQuery", retentionFilter: { period: "Hour", totalIntervals: 100_000 } }),
    ];
  }
  return [];
}
