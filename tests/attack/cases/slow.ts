// Strangers begin many large requests and never end them, on the app itself and through the proxies that people have
// in front of it. The app must keep its memory, and go on to take the events of others.
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";
import { Client, type Place } from "../client.ts";
import { type Running, withProxy } from "../proxy.ts";

const SECONDS = 12;
/** Of the memory of the container: 500 of 768 MB. */
export const MOST = 0.65;

interface Slow {
  what: string;
  many: number;
  head: string;
  /** Bytes at once, before single ones that keep the request alive. */
  bytes: number;
  /** Instead of sending slowly, they take nothing of the answer. */
  takesNothing?: boolean;
}

const post = (path: string, length: number) => `POST ${path} HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\ncontent-length: ${length}\r\n\r\n`;
export const ALL: Slow[] = [
  { what: "events, 1 MB", many: 600, head: post("/batch/", 1_100_000), bytes: 1_000_000 },
  { what: "events, 100 KB", many: 2000, head: post("/batch/", 200_000), bytes: 100_000 },
  { what: "recordings, 5 MB", many: 200, head: post("/s/", 6_000_000), bytes: 5_000_000 },
  { what: "flags, 1 MB", many: 600, head: post("/flags/?v=2", 1_100_000), bytes: 1_000_000 },
  { what: "logs, 1 MB", many: 600, head: post("/i/v1/logs", 1_100_000), bytes: 1_000_000 },
  { what: "a login, 60 KB", many: 2000, head: post("/api/login/", 64_000), bytes: 60_000 },
  { what: "headers, 300 KB", many: 2000, head: "GET / HTTP/1.1\r\nhost: x\r\nx-a: ", bytes: 300_000 },
  { what: "scripts that nobody takes", many: 2000, head: "GET /static/array.js HTTP/1.1\r\nhost: x\r\naccept-encoding: gzip\r\n\r\n", bytes: 0, takesNothing: true },
  { what: "documents that nobody takes", many: 2000, head: "GET /api/openapi.json HTTP/1.1\r\nhost: x\r\n\r\n", bytes: 0, takesNothing: true },
  { what: "connections without a request", many: 4000, head: "", bytes: 0 },
];

export default { name: "slow", run } satisfies Case;

/** Opens them within two seconds and holds them until `end`. */
export async function hold(url: string, slow: Slow, end: number, factor = 1, place?: Place) {
  const crowd = new Client(url, 64, place);
  const parts = [slow.head, Buffer.alloc(slow.bytes, "x"), ...Array.from({ length: Math.ceil((end - Date.now()) / 500) }, () => "x")];
  const many = slow.many * factor;
  await Promise.all(Array.from({ length: many }, async (_, number) => {
    await sleep((number * 2000) / many);
    // Whoever is thrown out comes back.
    while (Date.now() < end - 1000) {
      if (slow.takesNothing) await crowd.ignore(slow.head, end - Date.now());
      else await crowd.raw(slow.head ? parts : [], 500, end - Date.now());
      await sleep(200);
    }
  }));
  crowd.close();
}

async function run({ stack, world, quick }: Setting) {
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const limit = stack.limitMb("app");
  const json = { "content-type": "application/json" };
  const { token } = world.team;
  const event = (size: number) => JSON.stringify({ api_key: token, batch: [{ event: "other", distinct_id: "b", properties: { a: "x".repeat(size) } }] });
  const others = [
    { name: "events", sent: { method: "POST", path: "/batch/", headers: json, body: event(200) } },
    { name: "larger events", sent: { method: "POST", path: "/batch/", headers: json, body: event(300_000) } },
    { name: "flags", sent: { method: "POST", path: "/flags/?v=2", headers: json, body: JSON.stringify({ token, distinct_id: "b" }) } },
    { name: "pages", sent: { method: "GET", path: "/login", headers: { accept: "text/html" } } },
  ];

  const attack = async (place: string, url: string, slow: Slow, proxy?: Running) => {
    const crashes = await stack.crashes("app");
    const start = stack.heldMb("app").all;
    const end = Date.now() + SECONDS * 1000;
    const open = hold(url, slow, end);
    let [peak, proxyPeak] = [0, 0];
    let isProxyThere = true;
    const lines = others.map(async ({ name, sent }) => {
      const client = new Client(url, 1);
      let [asked, failed, slowest, status] = [0, 0, 0, 0];
      while (Date.now() < end) {
        const answer = await client.send(sent);
        asked++;
        if (answer.status !== 200) [failed, status] = [failed + 1, answer.status];
        slowest = Math.max(slowest, answer.ms);
        peak = Math.max(peak, stack.heldMb("app").all);
        if (proxy && name === "pages") {
          const memory = await proxy.memoryMb();
          if (memory === undefined) isProxyThere = false;
          else proxyPeak = Math.max(proxyPeak, memory);
        }
        await sleep(100);
      }
      client.close();
      return { name, asked, failed, slowest, status };
    });
    const results = await Promise.all(lines);
    await open;
    const ended = (await stack.crashes("app")) - crashes;
    const where = `${slow.many} x ${slow.what}, ${place}`;
    if (ended > 0) problems.push(`${where}: the app ended ${ended} times`);
    // Others make these, and docs/operations.md says what helps.
    const isOurs = !proxy || place === "the gate";
    if (isOurs && !isProxyThere) problems.push(`${where}: the proxy ended`);
    if (peak > limit * MOST) problems.push(`${where}: the app used ${peak.toFixed(0)} of ${limit.toFixed(0)} MB`);
    for (const { name, asked, failed, slowest, status } of isOurs ? results : []) {
      // The intake may refuse larger ones while it is full. SDKs send them again.
      if (failed > 0 && !(name === "larger events" && status === 503)) problems.push(`${where}: ${failed} of ${asked} ${name} of others failed, such as with ${status}`);
      if (slowest > 5000) problems.push(`${where}: ${name} of others took up to ${(slowest / 1000).toFixed(1)} s`);
    }
    const text = results.map(({ name, asked, failed, slowest }) => `${name} ${failed}/${asked} failed, ${slowest.toFixed(0)} ms`).join("; ");
    facts.push([where, `${start.toFixed(0)} → ${peak.toFixed(0)} MB, ended ${ended} times; ${text}`]);
    if (proxy) facts.push([`${where}: memory of the proxy`, `${proxyPeak.toFixed(0)} MB${isProxyThere ? "" : ", then it ended"}`]);
    if (proxy && !isProxyThere) await proxy.again();
    // So that the next one begins with what is normal.
    if (ended > 0) await stack.ready("app", 60);
    await sleep(3000);
  };

  for (const slow of ALL) await attack("direct", stack.directUrl, slow);
  for (const name of ["Traefik", "Caddy", "the gate"] as const) {
    await withProxy(name, stack.directUrl.replace("http://", ""), async (proxy) => {
      // The others take a quarter of an hour.
      const all = quick ? ALL.filter(({ what }) => what.startsWith("headers")) : ALL;
      for (const slow of all) await attack(name, proxy.url, slow, proxy);
    });
  }
  return { problems, facts };
}
