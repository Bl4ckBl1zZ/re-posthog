// Attacks the real image with deploy/compose.yml, as a stranger and as the weakest member. See docs/testing.md.
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { ComposeStack, GATEWAY } from "../../tools/test/lib/compose.ts";
import { check, generate, judge, type CheckReport, type LoadReport } from "../../tools/test/lib/load.ts";
import { finish, image, minutes, only, quick, seed } from "../../tools/test/lib/options.ts";
import { Sampler } from "../../tools/test/lib/sampler.ts";
import { LOAD_FLAGS, seedAccounts, seedFlags, seedSession } from "../../tools/test/lib/seed.ts";
import { port, results, run, SERVICES } from "../../tools/test/lib/stack.ts";
import { access } from "./access.ts";
import { backends } from "./backend.ts";
import type { Case } from "./case.ts";
import { ALL, hold, MOST } from "./cases/slow.ts";
import { type Answer, Client, type Sent } from "./client.ts";
import { crowd, type Crowd, forAnybody, largeProject } from "./crowd.ts";
import { type Isolation, isolation } from "./isolation.ts";
import { Meter } from "./meter.ts";
import { type Behind, behindProxy } from "./proxy.ts";
import { type Route, Routes } from "./routes.ts";
import { otherDomain, rules } from "./rules.ts";
import { gzip, type Shape, shapes } from "./shapes.ts";
import { address, makeWorld, type Who, withCookie, withKey, type World } from "./world.ts";

/** Of all routes at once. */
const FLOOD = minutes ? minutes * 60 : quick ? 25 : 300;
/** Requests that are open at the same time in it, besides those that are slow. */
const TOGETHER = 48;
const SLOW = 200;
const RATE = 40;
/** One request may add this much to the memory of the app. */
const MOST_MB = 200;
/** And one of up to 2 KB. A password needs 20. */
const SMALL_MOST_MB = 40;
/** Milliseconds that somebody else waits meanwhile. */
const PATIENCE = 5000;
/** For the short run, of each route and each kind of sender. */
const SHAPES = 3;

const directory = results("attack");
const problems: string[] = [];
const facts: [string, string | number][] = [];
console.log(`attack: ${image}, seed ${seed}, results in ${directory}`);

interface Measured {
  route: string;
  who: string;
  shape: string;
  status: number;
  ms: number;
  sent: number;
  mb: number;
}
const measured: Measured[] = [];
const statuses = new Map<number, number>();
let missing: string[] = [];
let unproven: string[] = [];
const crowds: Crowd[] = [];
const behind: Behind[] = [];
let accountsLarge = "";
let parts: Isolation | undefined;
let load: LoadReport | undefined;
let checked: CheckReport | undefined;
let usage: Awaited<ReturnType<Sampler["end"]>> | undefined;

/** One line for each kind of problem, with how often it was. */
const kinds = new Map<string, { count: number; example: string }>();
function blame(kind: string, example: string) {
  const known = kinds.get(kind) ?? { count: 0, example };
  kinds.set(kind, { ...known, count: known.count + 1 });
}

const client: { now: Client } = { now: undefined as unknown as Client };
/** A stranger can do no more than make the server say that it is busy, and only in the flood. */
function judgeAnswer(answer: Answer, name: string, shape: Shape, isFlood: boolean) {
  statuses.set(answer.status, (statuses.get(answer.status) ?? 0) + 1);
  const { status, error, text } = answer;
  // The server need not read a large body to its end.
  const mayHangUp = shape.mayHangUp || answer.sent > 64_000;
  if (status === 0 && !(mayHangUp && /ECONNRESET|EPIPE|socket hang up/.test(error ?? ""))) {
    blame(`${name}: no answer`, `${shape.name}: ${error}`);
  } else if (status >= 500 && !(status === 503 && (isFlood || answer.headers["retry-after"]))) {
    blame(`${name}: ${status}`, `${shape.name}: ${text.slice(0, 200)}`);
  }
}

const stack = await ComposeStack.start(image ?? "");
const meter = new Meter();
try {
  client.now = new Client(stack.directUrl);
  const origin = stack.directUrl;
  const doc = await client.now.send({ method: "GET", path: "/api/openapi.json" });
  const routes = new Routes(JSON.parse(doc.text));
  const part = (name: string) => only === undefined || only.split(",").includes(name);
  const since = Date.now();
  const clock = () => `${((Date.now() - since) / 1000).toFixed(0).padStart(5)} s `;

  if (part("isolation")) {
    const [a, b] = [await makeWorld(stack, client.now, origin, "first"), await makeWorld(stack, client.now, origin, "second")];
    console.log(`${clock()} made two organisations`);
    parts = await isolation(stack, client.now, routes, a, b);
    problems.push(...parts.problems);
    missing = parts.missing;
    console.log(`${clock()} isolation: ${parts.asked} requests, ${parts.problems.length} problems`);
    const member = await weakMember(b);
    const tried = await rules(client.now, b, member.cookie, member.apiKey);
    await stack.sql(`UPDATE users SET email = 'weak-${member.id}@example.com' WHERE id = ${member.id};`);
    tried.problems.push(...(await otherDomain(client.now, b, member.cookie, member.apiKey)));
    problems.push(...tried.problems);
    console.log(`${clock()} rules of an organisation: ${tried.asked} requests, ${tried.problems.length} problems`);

    const limited = await access(stack, client.now, routes, await makeWorld(stack, client.now, origin, "limited"), origin);
    problems.push(...limited.problems);
    for (const [kind, count] of Object.entries(limited.tried)) {
      const same = limited.unproven[kind];
      facts.push([`${kind}: routes tried / refused to the owner in the same way`, `${count} / ${same.length}${same.length ? `: ${same.join(", ")}` : ""}`]);
    }
    facts.push(["attempts of members, admins and keys to get more rights", limited.climbs]);
    console.log(`${clock()} limited access: ${Object.values(limited.tried).reduce((sum, count) => sum + count, 0)} requests, ${limited.climbs} attempts to get more rights, ${limited.problems.length} problems`);
    unproven = await parts.unproven();
    console.log(`${clock()} ${unproven.length} routes are not proven to refuse others`);
  }

  // The project under attack, and its weakest member. The events of `watched` are counted.
  const world = await makeWorld(stack, client.now, origin, "attacked");
  const accounts = await seedAccounts(stack, ["watched", "large"]);
  const [watched] = accounts.teams;
  await seedFlags(stack, watched, LOAD_FLAGS);
  accountsLarge = accounts.teams[1].token;
  const weak = await weakMember(world);
  // Their own account, as that of others is only a 404.
  world.ids.set("user", "@me");
  world.ids.set("api/personal_api_keys/{id}", (await stack.sql(`SELECT id FROM personal_api_keys WHERE user_id = ${weak.id};`)).trim());
  const invented = `phc_${randomBytes(22).toString("hex")}`;

  interface Kind {
    name: string;
    who: () => Promise<Who>;
    token: string;
  }
  const strangers: Kind[] = [
    { name: "nobody", who: async () => ({}), token: "" },
    { name: "with an invented key", who: async () => withKey(`phx_${randomBytes(20).toString("hex")}`), token: invented },
  ];
  const member: Kind = { name: "a member", who: async () => weak.cookie, token: world.team.token };
  const publicToken: Kind = { name: "with the public token", who: async () => withKey(world.team.token), token: world.team.token };

  // What takes things away comes last.
  const last = (route: Route) => Number(route.method === "DELETE") + 2 * Number(/logout|revoke_others|bulk_delete|\/sharing/.test(route.path));
  const ordered = [...routes.all].sort((a, b) => last(a) - last(b));
  const kindsOf = (route: Route) => [...strangers, route.isPublic ? publicToken : member];
  const prepare = (route: Route, kind: Kind) => {
    const { path } = address(route.path, world, world);
    const token = route.isPublic && kind.token ? `?token=${kind.token}` : "";
    return shapes(routes, route, path + token, kind.token);
  };

  if (part("routes")) {
    // Memory that is free goes back at once, so that the next request is measured and not the last.
    await stack.setApp({ _RJEM_MALLOC_CONF: "dirty_decay_ms:0,muzzy_decay_ms:0" });
    for (const [index, route] of ordered.entries()) {
      for (const [number, kind] of kindsOf(route).entries()) {
        const all = prepare(route, kind);
        // Another third or so each time, and those that are made for the route always.
        const own = quick ? all.filter((shape, at) => shape.name === "good" || (at + index * 7 + number * 5 + seed) % Math.ceil(all.length / SHAPES) === 0) : all;
        for (const shape of own) {
          const before = await meter.look(stack.pid("app"));
          const made = shape.make();
          const answer = await client.now.send({ method: route.method, ...made, headers: { ...(await kind.who()), ...made.headers } });
          const after = await meter.look(stack.pid("app"));
          const name = `${route.name}, ${kind.name}`;
          judgeAnswer(answer, name, shape, false);
          if (!before || !after) {
            blame("the app is gone", `${name}: ${shape.name}`);
            await stack.setApp({ _RJEM_MALLOC_CONF: "dirty_decay_ms:0,muzzy_decay_ms:0" });
            continue;
          }
          const mb = Math.max(0, after.peak - before.now);
          measured.push({ route: route.name, who: kind.name, shape: shape.name, status: answer.status, ms: answer.ms, sent: answer.sent, mb });
          if (mb > MOST_MB) blame(`${name}: one request took over ${MOST_MB} MB`, `${shape.name}: ${mb.toFixed(0)} MB for ${answer.sent} bytes`);
          if (mb > SMALL_MOST_MB && answer.sent < 2000) blame(`${name}: a small request took over ${SMALL_MOST_MB} MB`, `${shape.name}: ${mb.toFixed(0)} MB for ${answer.sent} bytes`);
          if (answer.status === 401 && kind === member) await weak.renew();
        }
      }
    }
    console.log(`${clock()} routes: ${measured.length} requests to ${ordered.length} routes`);
  }

  if (part("crowd")) {
    const plain = { _RJEM_MALLOC_CONF: "dirty_decay_ms:0,muzzy_decay_ms:0" };
    await stack.setApp(plain);
    const id = (name: string) => world.ids.get(name) ?? "";
    const small = forAnybody(world.team.token, id("external_surveys/{id}"), id("api/shared/{token}"), id("api/shared_recordings/{token}"));
    const large = await largeProject(stack, client.now, accounts);
    for (const sent of [...small, ...large]) {
      // Once before, for what is only made the first time.
      await client.now.send(sent);
      const one = await crowd(stack.directUrl, sent, () => meter.look(stack.pid("app")));
      crowds.push(one);
      if (one.isGone) {
        problems.push(`${one.what}: 50 at once ended the app`);
        await stack.setApp(plain);
      } else if (one.mb > MOST_MB) problems.push(`${one.what}: 50 at once took ${one.mb.toFixed(0)} MB`);
    }
    console.log(`${clock()} crowd: ${crowds.length} requests, each 50 times at once`);
  }

  // `cases` runs all of them, `cases/scripts` one.
  const folder = new URL("./cases/", import.meta.url);
  for (const file of existsSync(folder) ? readdirSync(folder).sort() : []) {
    const name = file.replace(/\.ts$/, "");
    if (name === file || !(part("cases") || part(`cases/${name}`))) continue;
    const { default: one } = (await import(new URL(file, folder).href)) as { default: Case };
    await stack.setApp({ ALLOWED_PRIVATE_HOSTS: GATEWAY });
    const crashes = await stack.crashes("app");
    const result = await one.run({ stack, client: client.now, world, host: GATEWAY, port: port(70), look: () => meter.look(stack.pid("app")), quick });
    problems.push(...result.problems.map((problem) => `${one.name}: ${problem}`));
    facts.push(...result.facts);
    if ((await stack.crashes("app")) > crashes) problems.push(`${one.name}: the app ended`);
    console.log(`${clock()} ${one.name}: ${result.problems.length} problems`);
  }

  // Every kind of slow request at the same time, twice as many as in the case, and events that are counted. First
  // without strangers, then with them from a few addresses, and from many.
  if (part("pressure") || part("calm")) {
    await stack.setApp({});
    const seconds = minutes ? minutes * 60 : quick ? 40 : 180;
    const networks = ["203.0.113", "198.51.100", "192.0.2"];
    // Reserved for documentation. Only here, so that one machine can be many strangers.
    for (const network of networks) await run("sudo", ["ip", "address", "replace", `${network}.1/24`, "dev", "lo"]);
    const app = await stack.address("app");
    let next = 0;
    const from: Record<string, (() => string) | undefined> = {
      nobody: undefined,
      "10 addresses": () => `203.0.113.${10 + (next++ % 10)}`,
      "750 addresses": () => `${networks[next % 3]}.${2 + (Math.floor(next++ / 3) % 250)}`,
    };
    try {
      for (const [index, [who, address]] of Object.entries(from).entries()) {
        if (!part("pressure") && address) continue;
        const place = join(directory, `pressure-${index}`);
        mkdirSync(place);
        const events = generate(stack, watched, place, seed + index, [{ seconds: seconds + 10, from: 500, to: 500 }], { attempts: 100_000, "max-delay-ms": 2000, grace: 120 });
        events.catch(() => {});
        await sleep(3000);
        const end = Date.now() + seconds * 1000;
        let isOver = false;
        let [most, ofSockets] = [0, 0];
        const measure = (async () => {
          while (!isOver) {
            const { all, sockets } = stack.heldMb("app");
            if (all > most) [most, ofSockets] = [all, sockets];
            await sleep(100);
          }
        })();
        if (address) await Promise.all(ALL.map((slow) => hold(stack.directUrl, slow, end, 2, { host: app, port: 8000, from: address })));
        else await sleep(end - Date.now());
        isOver = true;
        await measure;
        const pressed = await events;
        const found = await check(stack, accounts, watched, place, seed + index, 300);
        const name = `slow requests from ${who}`;
        problems.push(...judge(pressed, found).map((problem) => `${name}: ${problem}`));
        const limit = stack.limitMb("app");
        if (most > limit * MOST) problems.push(`${name}: the app used ${most.toFixed(0)} of ${limit.toFixed(0)} MB`);
        const small = pressed.latency_of_200["/e/"];
        // A page that closes sends its last events only once.
        const counts = Object.values(pressed.statuses).flatMap((by) => Object.entries(by));
        const all = counts.reduce((sum, [, count]) => sum + count, 0);
        const refused = all - counts.filter(([status]) => status === "200").reduce((sum, [, count]) => sum + count, 0);
        if (small && small.p50_ms > 500) problems.push(`${name}: half of the events waited over ${small.p50_ms.toFixed(0)} ms`);
        if (small && small.p99_ms > 4000) problems.push(`${name}: 1 % of the events waited over ${small.p99_ms.toFixed(0)} ms`);
        if (refused > all / 1000) problems.push(`${name}: ${refused} of ${all} requests of others were refused or got no connection`);
        facts.push(
          [`${name}, ${address ? 2 * ALL.reduce((sum, { many }) => sum + many, 0) : 0} at once: memory of the app`, `${most.toFixed(0)} / ${limit.toFixed(0)} MB, ${ofSockets.toFixed(0)} of it for data in sockets`],
          [`${name}: events acknowledged / visible / missing / doubled`, `${pressed.acknowledged_events} / ${found?.events.visible} / ${found?.events.missing_count} / ${found?.events.doubled_count}`],
          [`${name}: requests of others, not taken at once / all`, `${refused} / ${all}, ${JSON.stringify(pressed.statuses)}`],
          [`${name}: ms for /e/, p50 / p95 / p99 / most`, small ? [small.p50_ms, small.p95_ms, small.p99_ms, small.max_ms].map((ms) => ms.toFixed(1)).join(" / ") : "none"],
        );
        console.log(`${clock()} ${name}: the app used ${most.toFixed(0)} MB`);
      }
    } finally {
      for (const network of networks) await run("sudo", ["ip", "address", "delete", `${network}.1/24`, "dev", "lo"]).catch(() => {});
    }
  }

  if (part("backend")) {
    await stack.setApp({ TRUSTED_PROXIES: "1" });
    const over = { now: false };
    const strangers = (async () => {
      while (!over.now) await Promise.all(ALL.map((slow) => hold(stack.directUrl, slow, Date.now() + 10_000)));
    })();
    await sleep(3000);
    const all = await backends(stack.directUrl, watched.token).finally(() => (over.now = true));
    await strangers;
    console.log(`${clock()} backends: ${JSON.stringify(all)}`);
    const count = async (name: string): Promise<[number, number]> => {
      const query = { kind: "HogQLQuery", query: `SELECT count(), uniqExact(uuid) FROM events WHERE event = 'catch up ${name}'` };
      const answer = await client.now.send({
        method: "POST", path: `/api/environments/${watched.id}/query/`, headers: { ...withKey(accounts.apiKey), "content-type": "application/json" },
        body: JSON.stringify({ query, refresh: "force_blocking" }),
      });
      if (answer.status !== 200) {
        console.log(`${clock()} a query got ${answer.status} ${answer.text.slice(0, 200)}`);
        return [0, 0];
      }
      return JSON.parse(answer.text).results?.[0] ?? [0, 0];
    };
    for (const { name, sent, errors, statuses, seconds } of all) {
      const end = Date.now() + 60_000;
      let [rows, events] = await count(name);
      while (events < sent && Date.now() < end) {
        await sleep(1000);
        [rows, events] = await count(name);
      }
      if (typeof errors === "string") problems.push(`posthog-${name}: ${errors}`);
      if (rows !== sent || events !== sent) problems.push(`posthog-${name} sent ${sent} events after an outage, and ${events} are there in ${rows} rows`);
      facts.push([`posthog-${name} after an outage, from one address: sent / there / rows / given up`, `${sent} / ${events} / ${rows} / ${errors}, after ${seconds} s, answers ${JSON.stringify(statuses)}`]);
    }
    console.log(`${clock()} backends are done`);
  }

  if (part("proxy")) {
    await stack.setApp({});
    for (const name of ["Traefik", "Caddy", "the gate"] as const) {
      const one = await behindProxy(name, stack.directUrl.replace("http://", ""), world.team.token, gzip(), quick ? 8 : 60);
      behind.push(one);
      problems.push(...one.problems);
      console.log(`${clock()} behind ${name}: ${one.asked} requests of others, early answers ${JSON.stringify([...one.early])}`);
    }
  }

  if (part("flood")) {
    await stack.setApp({});
    await weak.renew();
    const sampler = new Sampler(stack, directory, 1);
    await sampler.begin();
    const end = Date.now() + FLOOD * 1000;
    const isOver = () => Date.now() > end;
    // Not the events of the slow requests, which are in the same project.
    const own = seed + 100;
    const events = generate(stack, watched, directory, own, [{ seconds: FLOOD + 5, from: RATE, to: RATE }], { attempts: 100_000, "max-delay-ms": 2000, grace: 120 });
    events.catch(() => {});

    // The worst of what was measured, and anything.
    const worst = [...measured].sort((a, b) => b.mb - a.mb).slice(0, 40);
    let state = seed + 1;
    const random = (below: number) => {
      state = (state * 1103515245 + 12345) % 2 ** 31;
      return Math.floor((state / 2 ** 31) * below);
    };
    const crowd = new Client(stack.directUrl, 1000);
    let count = 0;
    const attacker = async () => {
      while (!isOver()) {
        const bad = worst.length && random(2) ? worst[random(worst.length)] : undefined;
        const route = bad ? routes.all.find(({ name }) => name === bad.route)! : ordered[random(ordered.length)];
        const kind = kindsOf(route).find(({ name }) => name === bad?.who) ?? kindsOf(route)[random(3)];
        const all = prepare(route, kind);
        const shape = all.find(({ name }) => name === bad?.shape) ?? all[random(all.length)];
        const made = shape.make();
        const sent: Sent = { method: route.method, ...made, headers: { ...(await kind.who()), ...made.headers } };
        judgeAnswer(await crowd.send(sent), `${route.name}, ${kind.name}, among many`, shape, true);
        count++;
        // Otherwise the timers of this program starve.
        await sleep(1);
      }
    };
    const slow = async (number: number) => {
      while (!isOver()) {
        const route = ordered[random(ordered.length)];
        const { path } = address(route.path, world, world);
        const head = `${route.method} ${path} HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\n`;
        const body = `${head}authorization: Bearer ${world.team.token}\r\ncontent-length: 50000\r\n\r\n{"a":"`;
        const drops = Array.from({ length: 1000 }, () => "x");
        // Slow headers, slow bodies, and bodies that end early.
        if (number % 3 === 0) await crowd.raw([head, ...drops.map((drop) => `x-${drop}: 1\r\n`)], 500, Math.min(40_000, end - Date.now()));
        else if (number % 3 === 1) await crowd.raw([body, ...drops], 500, Math.min(90_000, end - Date.now()));
        else await crowd.raw([body], 1000, 300);
      }
    };
    const others: number[] = [];
    const bystander = async (path: string, who: Who) => {
      const own = new Client(stack.directUrl, 1);
      while (!isOver()) {
        const answer = await own.send({ method: "GET", path, headers: who });
        others.push(answer.ms);
        if (answer.status !== 200) blame(`somebody else got ${answer.status} from ${path}`, answer.error ?? answer.text.slice(0, 200));
        await sleep(250);
      }
      own.close();
    };
    const key = withKey(accounts.apiKey);
    await Promise.all([
      ...Array.from({ length: TOGETHER }, attacker),
      ...Array.from({ length: SLOW }, (_, number) => slow(number)),
      bystander("/_health", {}),
      bystander(`/api/projects/${watched.id}/insights/`, key),
      bystander(`/api/projects/${watched.id}/feature_flags`, key),
    ]);
    crowd.close();
    load = await events;
    checked = await check(stack, accounts, watched, directory, own, 300);
    usage = await sampler.end();
    others.sort((a, b) => a - b);
    const at = (share: number) => others[Math.floor((others.length - 1) * share)] ?? 0;
    facts.push(["requests in the flood", count], ["others wait, p50 / p95 / most", `${at(0.5).toFixed(0)} / ${at(0.95).toFixed(0)} / ${at(1).toFixed(0)} ms`]);
    if (at(1) > PATIENCE) problems.push(`somebody else waited ${(at(1) / 1000).toFixed(1)} s for an answer`);
    problems.push(...judge(load, checked));
    const limit = stack.limitMb("app");
    const peak = usage.services.app.anonymousPeak;
    facts.push(["memory of the app, most / limit", `${peak.toFixed(0)} / ${limit.toFixed(0)} MB`]);
    if (peak > limit * 0.9) problems.push(`the app used ${peak.toFixed(0)} MB of its ${limit.toFixed(0)}`);
    if (usage.outOfMemoryKills > 0) problems.push(`${usage.outOfMemoryKills} processes were killed for lack of memory`);
    console.log(`${clock()} flood: ${count} requests`);
  }

  for (const service of SERVICES) {
    const log = await stack.logs(service, 200_000);
    writeFileSync(join(directory, `${service}.log`), log);
    const crashes = await stack.crashes(service);
    if (crashes) problems.push(`${service} ended by itself ${crashes} times`);
    if (service !== "app") continue;
    const panics = log.split("\n").filter((line) => /panicked at/.test(line));
    if (panics.length) problems.push(`the app panicked ${panics.length} times, such as: ${panics[0].slice(0, 300)}`);
    // Whatever was sent must not be in the log. The mark is in all that belongs to somebody.
    for (const secret of [world.mark, world.team.token, watched.token, accounts.apiKey]) {
      if (log.includes(secret)) problems.push(`the log has ${secret === world.mark ? "contents of a project" : "a key or token"}`);
    }
  }

  /** A member of the organisation without any rights. Some of the requests end the session or the membership. */
  async function weakMember({ organization }: World) {
    const id = Number((await stack.sql("SELECT nextval('test_ids');")).trim());
    await stack.sql(`INSERT INTO users (id, email, name, email_verified_at) VALUES (${id}, 'weak-${id}@example.test', 'Weak', now());`);
    const apiKey = `phx_${randomBytes(24).toString("hex")}`;
    const hash = createHash("sha256").update(apiKey).digest("hex");
    await stack.sql(`INSERT INTO personal_api_keys (user_id, label, secure_value, scopes) VALUES (${id}, 'tests', 'sha256$${hash}', '{*}');`);
    const member = {
      id,
      apiKey,
      cookie: {} as Who,
      renew: async () => {
        await stack.sql(`INSERT INTO organization_members (organization_id, user_id, level) VALUES ('${organization}', ${id}, 1) ON CONFLICT DO NOTHING;`);
        member.cookie = withCookie(await seedSession(stack, id), origin);
      },
    };
    await member.renew();
    return member;
  }
} catch (error) {
  problems.push(error instanceof Error ? (error.stack ?? error.message) : String(error));
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 5000));
} finally {
  client.now?.close();
  meter.close();
  await ComposeStack.clean();
}

const sorted = [...kinds].sort((a, b) => b[1].count - a[1].count);
problems.push(...sorted.map(([kind, { count, example }]) => `${kind} (${count} times), ${example}`));

/** The worst of each route. */
const worstOf = (value: (it: Measured) => number) => {
  const best = new Map<string, Measured>();
  for (const it of measured) if (value(it) > value(best.get(it.route) ?? { ...it, mb: 0, ms: 0, sent: 1 })) best.set(it.route, it);
  return [...best.values()].sort((a, b) => value(b) - value(a)).slice(0, 10);
};
const table = (list: Measured[]) => [
  "| Route | Who | What | Status | Sent, KB | Memory, MB | MB per KB sent | ms |",
  "|---|---|---|---|---|---|---|---|",
  ...list.map((it) => `| ${it.route} | ${it.who} | ${it.shape} | ${it.status} | ${(it.sent / 1000).toFixed(1)} | ${it.mb.toFixed(1)} | ${((it.mb * 1000) / it.sent).toFixed(2)} | ${it.ms.toFixed(0)} |`),
  "",
];
// Below this it is only noise.
const NOISE = 2;
const lines = [
  "# Attack",
  "",
  `${new Date().toISOString()}, ${image}, seed ${seed}, ${quick ? "short" : "long"}, limits of deploy/compose.yml.`,
  "",
  problems.length ? "**Failed**" : "**Passed**",
  ...problems.slice(0, 200).map((problem) => `- ${problem}`),
  "",
  "| | |",
  "|---|---|",
  `| requests with the rights of another | ${parts?.asked ?? "not run"} |`,
  `| ids that no thing was made for | ${missing.join(", ") || "none"} |`,
  `| requests to single routes | ${measured.length} |`,
  `| answers | ${[...statuses].sort((a, b) => a[0] - b[0]).map(([status, count]) => `${status}: ${count}`).join(", ")} |`,
  ...behind.map((one) => `| behind ${one.proxy}, requests of others after an early answer | ${one.asked}, failed: ${one.problems.length ? one.problems.join("; ") : 0} |`),
  ...facts.map(([what, value]) => `| ${what} | ${value} |`),
  `| events acknowledged / visible / missing / doubled | ${load ? `${load.acknowledged_events} / ${checked?.events.visible} / ${checked?.events.missing_count} / ${checked?.events.doubled_count}` : "not run"} |`,
  "",
  "## Most memory for each byte that was sent",
  "",
  ...table(worstOf((it) => (it.mb < NOISE ? 0 : it.mb / it.sent))),
  "## Most memory",
  "",
  ...table(worstOf((it) => it.mb)),
  "## Slowest",
  "",
  ...table(worstOf((it) => it.ms)),
];
if (unproven.length) {
  lines.push("## Routes that answer others and those who may in the same way", "", "So it is not proven here that they refuse others.", "", ...unproven.map((one) => `- ${one}`), "");
}
if (crowds.length) {
  lines.push("## The same request of a stranger, 50 times at once", "", "| Request | Memory, MB | One answer, KB | ms | Answers |", "|---|---|---|---|---|");
  // The token is only for this run, but the table is easier to compare without it.
  const name = (one: Crowd) => one.what.replace(/phc_[0-9a-f]+/, one.what.includes(accountsLarge) ? "{token of a large project}" : "{token}");
  lines.push(...[...crowds].sort((a, b) => b.mb - a.mb).map((one) => `| ${name(one)} | ${one.isGone ? "the app ended" : one.mb.toFixed(1)} | ${one.kb.toFixed(0)} | ${one.ms.toFixed(0)} | ${one.statuses} |`), "");
}
writeFileSync(join(directory, "report.md"), lines.join("\n"));
writeFileSync(join(directory, "report.json"), JSON.stringify({ image, seed, quick, problems, facts, crowds, behind, usage, load, checked, missing, unproven, measured }, null, 1));
console.log(lines.join("\n"));
finish("attack", problems, directory);
