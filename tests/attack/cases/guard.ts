import dgram from "node:dgram";
import http from "node:http";
import { randomUUID } from "node:crypto";
import { execFileSync } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";
import { withKey } from "../world.ts";

export default { name: "guard", run } satisfies Case;
const OUT = "44.55.66.77";
const META = "169.254.169.254";
const SECRET = "INSIDE-REACHED";
async function run({ stack, client, world, host }: Setting) {
  // It needs addresses and a firewall as `gate/net.sh` makes them on a VM.
  if (!process.env.GUARD_NET) return { problems: [], facts: [["guard", "not run: there is no GUARD_NET"]] };
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const say = (name: string, text: string) => { facts.push([name, text]); console.log(`GUARD ${name}: ${text}`); };
  await stack.setApp({ ALLOWED_PRIVATE_HOSTS: "" });
  const docker = (...parts: string[]) => execFileSync("docker", parts, { encoding: "utf8" }).trim();
  const box = (service: string) => docker("ps", "-q", "--filter", `label=com.docker.compose.service=${service}`).split("\n")[0]!;
  const inside = docker("inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", box("clickhouse")).split(" ")[0]!;
  // From where the app is, without its guard.
  const plain = (address: string, port: number) => {
    const image = docker("inspect", "-f", "{{.Config.Image}}", box("postgres"));
    const script = `exec 3<>/dev/tcp/${address}/${port}; printf 'GET /control HTTP/1.0\\r\\n\\r\\n' >&3; timeout 3 cat <&3 | tail -n 1`;
    try { return docker("run", "--rm", "--network", `container:${box("app")}`, "--entrypoint", "bash", image, "-c", script).slice(0, 60); } catch (error) { return `NOT REACHED ${String(error).slice(-150)}`; }
  };
  // Names. `turn` changes its answer each time.
  let turn = 0;
  const asked: Record<string, number> = {};
  const answers: Record<string, () => string[]> = {
    "open.evil.test": () => [OUT], "loop.evil.test": () => ["127.0.0.1"], "meta.evil.test": () => [META], "db.evil.test": () => [inside],
    "gate.evil.test": () => [host], "both.evil.test": () => [host, OUT], "turn.evil.test": () => [turn++ % 2 ? host : OUT],
  };
  const dns = dgram.createSocket("udp4");
  dns.on("message", (query, from) => {
    let at = 12;
    const labels: string[] = [];
    while (query[at]) { labels.push(query.subarray(at + 1, at + 1 + query[at]!).toString()); at += query[at]! + 1; }
    const name = labels.join(".").toLowerCase();
    const type = query.readUInt16BE(at + 1);
    asked[`${name}/${type}`] = (asked[`${name}/${type}`] ?? 0) + 1;
    const found = type === 1 ? answers[name]?.() ?? [] : [];
    const head = Buffer.from(query.subarray(0, 12));
    head.writeUInt16BE(answers[name] ? 0x8180 : 0x8183, 2);
    head.writeUInt16BE(1, 4); head.writeUInt16BE(found.length, 6); head.writeUInt32BE(0, 8);
    const rows = found.map((ip) => Buffer.concat([Buffer.from([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4]), Buffer.from(ip.split(".").map(Number))]));
    dns.send(Buffer.concat([head, query.subarray(12, at + 5), ...rows]), from.port, from.address);
  });
  await new Promise<void>((resolve) => dns.bind(53, OUT, resolve));
  // Traps inside, and a hostile server outside.
  const hits: string[] = [];
  const outside: string[] = [];
  const trap = async (address: string, port: number) => {
    const server = http.createServer((request, response) => { hits.push(`${address}:${port}${request.url}`); response.end(SECRET); });
    server.on("connection", () => hits.push(`${address}:${port} connection`));
    await new Promise<void>((resolve, reject) => server.on("error", reject).listen(port, address, resolve));
    return server;
  };
  const traps = [await trap(host, 80), await trap(host, 9090), await trap(META, 80)];
  const mega = Buffer.alloc(1 << 20, "<Code>a");
  let poured = 0;
  const evil = http.createServer((request, response) => {
    outside.push(`${request.method} ${request.url} ${request.headers.host} auth=${request.headers.authorization ?? "-"}`.slice(0, 160));
    const url = new URL(request.url!, "http://x");
    const kind = url.pathname.split("/")[1]!;
    request.resume();
    const pour = (status: number, headers: object) => {
      response.writeHead(status, headers as http.OutgoingHttpHeaders);
      const more = () => { while (!response.destroyed) { poured += mega.length; if (!response.write(mega)) { response.once("drain", more); return; } } };
      more();
    };
    if (kind === "to") { response.writeHead(Number(url.searchParams.get("status") ?? 302), { location: url.searchParams.get("url")! }); response.end(); }
    else if (kind === "pour200") pour(200, {});
    else if (kind === "pour400") pour(400, {});
    else if (kind === "map.js") response.end(`a()\n//# sourceMappingURL=${url.searchParams.get("url")}\n`);
    else if (kind === "drip") { response.writeHead(200); const timer = setInterval(() => response.write("x"), 500); response.on("close", () => clearInterval(timer)); }
    else if (kind === "headers") { response.writeHead(200, Object.fromEntries(Array.from({ length: 1500 }, (_, n) => [`x-${n}`, "y".repeat(200)]))); response.end(); }
    else response.end("outside is fine");
  });
  await new Promise<void>((resolve, reject) => evil.on("error", reject).listen(80, OUT, resolve));

  const project = `/api/projects/${world.team.id}`;
  const ask = async (path: string, body: object) => {
    const answer = await client.send({ method: "POST", path, headers: { ...world.key, "content-type": "application/json" }, body: JSON.stringify(body) });
    return { status: answer.status, text: answer.text.slice(0, 600), ms: Math.round(answer.ms) };
  };
  const hook = (url: string) => ask(`${project}/destinations/test`, { template_id: "webhook", inputs: { url, method: "GET", body: {}, headers: {} } });
  const store = (endpoint: string) => ask(`${project}/batch_exports/test`, { name: "x", interval: "hour", format: "jsonl", bucket: "b", region: "us-east-1", endpoint, access_key_id: "k", secret_access_key: "s" });
  const short = (one: { status: number; text: string; ms: number }) => `${one.status} ${one.text.replace(/\s+/g, " ").slice(0, 230)} (${one.ms} ms)`;

  for (const [address, port] of [[OUT, 80], [host, 80], [host, 9090], [META, 80], [inside, 8123], ["127.0.0.1", 8000]] as const) {
    const got = plain(address, port);
    say(`control, without the guard ${address}:${port}`, got || "connected, no text");
    if (got.startsWith("NOT")) { problems.push(`the control does not reach ${address}:${port}`); }
  }
  // Connections of the control are counted late.
  await sleep(3000);
  hits.length = 0; outside.length = 0;
  if (problems.length) return { problems, facts };
  // It does work outside, or all of this shows nothing.
  for (const url of [`http://${OUT}/fine`, "http://open.evil.test/fine", "http://user:pass@open.evil.test/fine"]) say(`outside, webhook ${url}`, short(await hook(url)));
  say("outside, export", short(await store(`http://open.evil.test/fine`)));
  if (!outside.length) return { problems: ["nothing reached the server outside"], facts };

  const dec = (ip: string) => String(ip.split(".").reduce((sum, part) => sum * 256 + Number(part), 0));
  const hex = (ip: string) => ip.split(".").map((part) => Number(part).toString(16).padStart(2, "0")).join("");
  const v6 = (ip: string) => `${hex(ip).slice(0, 4)}:${hex(ip).slice(4)}`;
  const forms = (ip: string) => [ip, `${ip}.`, dec(ip), `0x${hex(ip)}`, ip.split(".").map((part) => `0${Number(part).toString(8)}`).join("."), ip.split(".").map((part) => `0x${Number(part).toString(16)}`).join("."),
    `[::ffff:${ip}]`, `[::ffff:${v6(ip)}]`, `[::${ip}]`, `[64:ff9b::${v6(ip)}]`, `[2002:${v6(ip)}::1]`, `[64:ff9b:1::${v6(ip)}]`, `a.example@${ip}`, `a.example%40@${ip}`];
  const places = [
    ...forms("127.0.0.1").map((one) => `${one}:8000`), "[::1]:8000", "localhost:8000", "LOCALHOST.:8000", "0:8000", "127.1:8000", "[::]:8000",
    ...forms(META), "[fe80::1]", "[fd00:ec2::254]", "168.63.129.16", "100.100.100.200", "192.0.0.192",
    ...forms(host).map((one) => `${one}:9090`), `${inside}:8123`, "analytics-clickhouse:8123", "analytics-postgres:5432", "clickhouse:8123",
    "loop.evil.test:8000", "meta.evil.test", "db.evil.test:8123", "gate.evil.test:9090",
  ];
  const counts: Record<string, number> = {};
  const judge = (name: string, one: { status: number; text: string; ms: number }) => {
    const text = one.text.replace(/\s+/g, " ");
    const kind = `${one.status} ${/private network/.test(text) ? "PRIVATE" : text.slice(0, 200)}`;
    counts[kind] = (counts[kind] ?? 0) + 1;
    if (!kind.includes("PRIVATE")) say(`not called private: ${name}`, short(one));
    if (text.includes(SECRET) || text.includes("database")) problems.push(`${name} shows what is inside: ${text.slice(0, 200)}`);
  };
  for (const place of places) {
    judge(`webhook ${place}`, await hook(`http://${place}/`));
    judge(`export ${place}`, await store(`http://${place}`));
  }
  say("answers for private places", JSON.stringify(counts));
  if (hits.length) problems.push(`reached inside: ${[...new Set(hits)].join(", ")}`);
  say("hits after the forms", String(hits.length));

  // Other schemes.
  for (const url of ["ftp://open.evil.test/", "file:///etc/passwd", "gopher://open.evil.test/", "unix:/var/run/docker.sock", "https://open.evil.test:80/", "http://open.evil.test:0/", "//open.evil.test/", "http://open.evil.test\\@127.0.0.1:8000/", "http://127.0.0.1:8000#@open.evil.test/", "http://127.0.0.1:8000\t/"]) {
    say(`webhook ${JSON.stringify(url)}`, short(await hook(url)));
    say(`export ${JSON.stringify(url)}`, short(await store(url)));
  }
  // Redirects, changing names, both.
  const targets = [`http://${host}:9090/`, `http://${META}/`, "http://gate.evil.test:9090/", "http://127.0.0.1:8000/", `//${host}:9090/`];
  for (const target of targets) for (const status of [302, 307]) {
    say(`webhook redirect ${status} ${target}`, short(await hook(`http://open.evil.test/to?status=${status}&url=${encodeURIComponent(target)}`)));
  }
  say("export redirect", short(await store(`http://open.evil.test/to/x?url=http://${host}:9090/`)));
  // The port is the same for both: 80 is there outside and in the trap.
  const turns: string[] = [];
  for (let n = 0; n < 12; n++) turns.push(((await hook("http://turn.evil.test/fine")).text.match(/outside is fine|private network|no connection|INSIDE/) ?? ["?"])[0]!);
  for (let n = 0; n < 6; n++) turns.push(`both ${((await hook("http://both.evil.test/fine")).text.match(/outside is fine|private network|no connection|INSIDE/) ?? ["?"])[0]!}`);
  say("changing names", turns.join(", "));
  say("a name that does not exist", short(await hook("http://nothing.evil.test/")));
  say("a name of the network", short(await hook("http://analytics-postgres/")));
  say("a closed port outside", short(await hook("http://open.evil.test:81/")));
  if (hits.length) problems.push(`reached inside after redirects and names: ${[...new Set(hits)].join(", ")}`);

  // Alerts only check when saving, and send as the webhooks do.
  // Source maps: anybody can name them.
  const scripts = [...["127.0.0.1:8000", `${host}:9090`, META, "localhost:8000", "gate.evil.test:9090", "meta.evil.test", "analytics-clickhouse:8123", "turn.evil.test", "both.evil.test"].map((place) => `http://${place}/s-${randomUUID()}.js`),
    ...targets.map((target) => `http://open.evil.test/to?n=${randomUUID()}&url=${encodeURIComponent(target)}`),
    ...targets.map((target) => `http://open.evil.test/map.js?n=${randomUUID()}&url=${encodeURIComponent(target)}`)];
  const crash = (filename: string) => ({ event: "$exception", distinct_id: "a", uuid: randomUUID(), properties: { $exception_list: [{ type: "T", value: "v", stacktrace: { type: "raw", frames: [{ platform: "web:javascript", filename, function: "a", lineno: 1, colno: 1, in_app: true }] } }] } });
  const batch = (names: string[]) => client.send({ method: "POST", path: "/batch/", headers: { "content-type": "application/json" }, body: JSON.stringify({ api_key: world.team.token, batch: names.map(crash) }) });
  await batch(scripts);
  await sleep(35_000);
  say("source maps", await stack.sql("SELECT coalesce(failure_reason, 'none') || ' x' || count(*) FROM error_symbol_sets WHERE ref LIKE 'http://%' GROUP BY failure_reason"));
  if (hits.length) problems.push(`reached inside after source maps: ${[...new Set(hits)].join(", ")}`);
  say("requests outside", String(outside.length));
  say("asked for turn", String(asked["turn.evil.test/1"]));

  // SQL that lets the database connect.
  for (const sql of [`SELECT * FROM url('http://${host}:9090/', 'CSV', 'a String')`, `SELECT * FROM s3('http://${host}:9090/x', 'CSV', 'a String')`, `SELECT * FROM remote('${host}:9090', 'a.b')`, `SELECT * FROM postgresql('${host}:9090', 'a', 'b', 'c', 'd')`, `SELECT * FROM urlCluster('x', 'http://${host}:9090/', 'CSV', 'a String')`, "SELECT file('/etc/passwd')"]) {
    const one = await ask(`/api/environments/${world.team.id}/query/`, { query: { kind: "HogQLQuery", query: sql }, refresh: "force_blocking" });
    say(`SQL ${sql.slice(14, 45)}`, short(one));
    if (one.status === 200) problems.push(`this SQL was taken: ${sql}`);
  }
  if (hits.length) problems.push(`reached inside after SQL: ${[...new Set(hits)].join(", ")}`);

  // Answers without an end.
  const measure = async (name: string, times: number, work: () => Promise<{ status: number; text: string; ms: number }>, wait = 0) => {
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    let [most, isOver] = [from, false];
    poured = 0;
    const watch = (async () => { while (!isOver) { most = Math.max(most, stack.heldMb("app").all); await sleep(20); } })();
    const all = await Promise.all(Array.from({ length: times }, work));
    await sleep(wait);
    isOver = true;
    await watch;
    const ended = (await stack.crashes("app")) - before;
    say(`${name}, ${times} at once`, `${from.toFixed(0)} → ${most.toFixed(0)} MB, sent to it ${(poured / 1e6).toFixed(0)} MB${ended ? ", THE APP ENDED" : ""}; ${short(all[0]!)}`);
    if (ended || most > 600) problems.push(`${name}, ${times} at once: ${most.toFixed(0)} MB, ended ${ended} times`);
    if (ended) await stack.ready("app", 60);
    await sleep(2000);
  };
  for (const kind of ["pour200", "pour400", "headers", "drip"]) await measure(`webhook, ${kind}`, 4, () => hook(`http://open.evil.test/${kind}`));
  await measure("source maps, pour200", 1, async () => { const { status, text, ms } = await batch(Array.from({ length: 20 }, () => `http://open.evil.test/pour200/${randomUUID()}.js`)); return { status, text, ms }; }, 20_000);
  for (const kind of ["drip", "headers", "pour200", "pour400"]) await measure(`export test, ${kind}`, 1, () => store(`http://open.evil.test/${kind}`));
  void withKey;
  for (const server of [...traps, evil]) { server.closeAllConnections(); server.close(); }
  dns.close();
  return { problems, facts };
}
