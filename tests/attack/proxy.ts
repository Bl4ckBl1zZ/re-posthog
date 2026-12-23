// A proxy keeps its connections to the app and sends requests of different clients on them. If the app answers one
// before it has read the body and hangs up, the next one, of somebody else, must not fail.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { LANE, LANE_DIR, port, run, until } from "../../tools/test/lib/stack.ts";
import { Client, type Sent } from "./client.ts";

const PORT = port(60);
const container = `${LANE}-attack-proxy`;
const folder = join(LANE_DIR, "attack-proxy");
/** Pairs of clients at the same time. */
const PAIRS = 12;

export type Proxy = "Traefik" | "Caddy" | "the gate";

/** On the network of this machine, as the app only listens there. Dokploy has Traefik, the docs have Caddy. */
function command(name: Proxy, app: string): { memory: string; run: string[] } {
  if (name === "the gate") {
    // The settings and the limit of the one that people can put in front.
    const text = readFileSync("deploy/compose.gate.yml", "utf8");
    const [, space, first] = text.match(/^( +)CADDYFILE: \|\n( +)/m) ?? [];
    if (space === undefined) throw new Error("deploy/compose.gate.yml has no CADDYFILE any more");
    const rest = text.slice(text.indexOf("CADDYFILE: |\n") + "CADDYFILE: |\n".length).split("\n");
    const end = rest.findIndex((line) => line.trim() !== "" && !line.startsWith(first));
    const settings = rest.slice(0, end).join("\n")
      .replace(/\$\{GATE_UPSTREAM\S*/, app).replace(":8000 {", `http://127.0.0.1:${PORT} {`).replace(":8001 {", `http://127.0.0.1:${PORT + 1} {`);
    writeFileSync(join(folder, "Caddyfile"), settings);
    const memory = text.match(/mem_limit: (\S+)/)?.[1] ?? "192m";
    const env = ["-e", `GOMEMLIMIT=${text.match(/GOMEMLIMIT: (\S+)/)?.[1] ?? ""}`];
    return { memory, run: [...env, "mirror.gcr.io/library/caddy:2", "caddy", "run", "--config", "/settings/Caddyfile"] };
  }
  if (name === "Caddy") {
    return { memory: "512m", run: ["mirror.gcr.io/library/caddy:2", "caddy", "reverse-proxy", "--from", `http://127.0.0.1:${PORT}`, "--to", app] };
  }
  const service = { loadBalancer: { servers: [{ url: `http://${app}` }] } };
  const router = { rule: "PathPrefix(`/`)", service: "app", entryPoints: ["web"] };
  // JSON is YAML too, but Traefik goes by the name.
  writeFileSync(join(folder, "app.yml"), JSON.stringify({ http: { routers: { app: router }, services: { app: service } } }));
  const options = [`--entrypoints.web.address=127.0.0.1:${PORT}`, "--entrypoints.web.http.maxheaderbytes=32768", "--providers.file.filename=/settings/app.yml"];
  return { memory: "512m", run: ["mirror.gcr.io/library/traefik:v3.8.0", ...options] };
}

export interface Running {
  url: string;
  /** Undefined if it has ended. */
  memoryMb(): Promise<number | undefined>;
  again(): Promise<void>;
}

/** `use` gets the proxy, which has the app behind it. */
export async function withProxy(name: Proxy, app: string, use: (proxy: Running) => Promise<void>) {
  mkdirSync(folder, { recursive: true });
  await remove();
  const labels = ["--label", "job=rewrite", "--label", `lane=${LANE}`];
  const { memory, run: what } = command(name, app);
  const at = what.findIndex((part) => part.startsWith("mirror."));
  const options = ["--network", "host", "--memory", memory, "--ulimit", "nofile=65536:65536", "-v", `${folder}:/settings:ro`, ...what.slice(0, at)];
  const url = `http://127.0.0.1:${PORT}`;
  const ready = () => until(`${name} is ready`, 30, async () => (await fetch(`${url}/_health`)).ok);
  const proxy: Running = {
    url,
    memoryMb: async () => {
      const [id, isRunning] = (await run("docker", ["inspect", "-f", "{{.Id}} {{.State.Running}}", container])).trim().split(" ");
      if (isRunning !== "true") return undefined;
      try {
        const text = readFileSync(`/sys/fs/cgroup/system.slice/docker-${id}.scope/memory.stat`, "utf8");
        return Number(text.match(/^anon (\d+)/m)?.[1] ?? 0) / 2 ** 20;
      } catch {
        return undefined;
      }
    },
    again: async () => {
      await run("docker", ["start", container]);
      await ready();
    },
  };
  try {
    await run("docker", ["run", "-d", "--name", container, ...labels, ...options, ...what.slice(at)]);
    await ready();
    await use(proxy);
  } finally {
    await remove();
  }
}

const remove = () => run("docker", ["rm", "-f", container]).catch(() => "");

const event = (token: string) => {
  const item = { event: "behind a proxy", distinct_id: "somebody else", properties: { a: "x".repeat(200) } };
  return JSON.stringify({ api_key: token, batch: [item] });
};
const json = { "content-type": "application/json" };
/** Get an answer before their body is read, or most of it. */
function early(token: string, gzipBomb: Buffer): Sent[] {
  const long = JSON.stringify({ a: "x".repeat(200_000) });
  return [
    { method: "POST", path: "/api/projects/", headers: json, body: long },
    { method: "POST", path: "/api/nope/", headers: json, body: long },
    { method: "POST", path: "/api/nope/", headers: json, body: '{"a":1}' },
    { method: "POST", path: "/api/login/", headers: json, body: long },
    { method: "POST", path: "/api/login/", headers: json, body: '{"email":"a@example.test","password":"x"}' },
    { method: "POST", path: "/batch/", headers: { ...json, "content-encoding": "gzip" }, body: gzipBomb },
    { method: "POST", path: "/batch/", headers: json, body: long },
    { method: "POST", path: "/flags/", headers: json, body: JSON.stringify({ token, distinct_id: "a", a: "x".repeat(3_000_000) }) },
    { method: "POST", path: "/i/v1/logs", headers: json, body: long },
  ];
}

export interface Behind {
  proxy: string;
  asked: number;
  early: Map<number, number>;
  problems: string[];
}

export async function behindProxy(name: Proxy, app: string, token: string, gzipBomb: Buffer, seconds: number): Promise<Behind> {
  const result: Behind = { proxy: name, asked: 0, early: new Map(), problems: [] };
  const failed = new Map<string, number>();
  await withProxy(name, app, async ({ url }) => {
    const bad = early(token, gzipBomb);
    const good: Sent[] = [
      { method: "POST", path: "/batch/", headers: json, body: event(token) },
      { method: "POST", path: "/e/", headers: json, body: event(token) },
      { method: "POST", path: "/flags/?v=2", headers: json, body: JSON.stringify({ token, distinct_id: "a" }) },
      { method: "GET", path: "/_health" },
    ];
    const end = Date.now() + seconds * 1000;
    const pair = async (number: number) => {
      const [attacker, other] = [new Client(url, 1), new Client(url, 1)];
      for (let turn = number; Date.now() < end; turn++) {
        const answer = await attacker.send(bad[turn % bad.length]);
        result.early.set(answer.status, (result.early.get(answer.status) ?? 0) + 1);
        // At once, on the connection that the proxy has just got back.
        const sent = good[(turn * 7) % good.length];
        const { status, error } = await other.send(sent);
        result.asked++;
        if (status !== 200) {
          const what = `${sent.method} ${sent.path} of somebody else: ${status || error}`;
          failed.set(what, (failed.get(what) ?? 0) + 1);
        }
      }
      attacker.close();
      other.close();
    };
    await Promise.all(Array.from({ length: PAIRS }, (_, number) => pair(number)));
  });
  for (const [what, count] of failed) result.problems.push(`behind ${name}, ${what}, ${count} of ${result.asked}`);
  return result;
}
