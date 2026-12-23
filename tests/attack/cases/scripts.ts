// Exceptions that are made to end the server or its reader of scripts. Anybody who knows the public token of a
// project can send them, and name a script that the server loads with its source map.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";
import { askClickHouse, serve } from "../scripts-server.ts";

const MANY = 50;
/** For the server to look at exceptions that it has accepted. */
const PATIENCE = 150_000;

/** 200 bytes of Rust that refer to their own parts: a million letters when they are written out. */
const BOMB = "_RINvC1a1bTETB7_B7_ETB9_B9_ETBh_Bh_ETBp_Bp_ETBx_Bx_ETBF_BF_ETBN_BN_ETBV_BV_ETB13_B13_ETB1b_B1b_ETB1l_B1l_ETB1v_B1v_ETB1F_B1F_ETB1P_B1P_ETB1Z_B1Z_ETB29_B29_ETB2j_B2j_ETB2t_B2t_ETB2D_B2D_ETB2N_B2N_EE";

/** Properties of an event that are small, but large when the server has worked on them. */
const program = (frame: object) => ({ platform: "native", lang: "rust", instruction_addr: "0x5010", image_addr: "0x5000", ...frame });
const raw = (frames: object[]) => ({ $exception_list: [{ type: "Small", value: "made up", stacktrace: { type: "raw", frames } }] });
const SMALL: Record<string, () => object> = {
  names: () => raw(Array.from({ length: 3000 }, () => program({ function: BOMB }))),
  // Of C++: reading it takes twice as long with each of these.
  nesting: () => raw([program({ function: `_Z1fI1a${"S_I".repeat(26)}` })]),
  empty: () => raw(Array.from({ length: 300_000 }, () => ({}))),
  exceptions: () => ({ $exception_list: Array.from({ length: 40_000 }, () => ({ type: "Small" })) }),
  images: () => ({
    $debug_images: [{ debug_id: "i".repeat(700_000), image_addr: "0x5000", image_size: 4096 }],
    ...raw(Array.from({ length: 2000 }, () => program({ function: "f" }))),
  }),
};

export default { name: "scripts", run } satisfies Case;

async function run({ stack, client, world, host }: Setting) {
  const problems: string[] = [];
  const facts: [string, string | number][] = [];
  // `host` is this machine in the network of the app.
  const address = host.replace(/\.\d+$/, ".200");
  await stack.setApp({ ALLOWED_PRIVATE_HOSTS: address });
  const server = await serve(address);

  const exception = (type: string, url?: string) => ({
    event: "$exception",
    distinct_id: "a",
    uuid: randomUUID(),
    properties: {
      $exception_list: [{
        type, value: "made up",
        ...(url && {
          stacktrace: { type: "raw", frames: [{ platform: "web:javascript", filename: url, function: "a", lineno: 1, colno: 1, in_app: true }] },
        }),
      }],
    },
  });
  const send = (batch: object[]) =>
    client.send({
      method: "POST", path: "/batch/", headers: { "content-type": "application/json" },
      body: JSON.stringify({ api_key: world.team.token, batch }),
    });
  /** True if the server got through all that was sent before this, and lost nothing. */
  const arrives = async (type: string) => {
    const end = Date.now() + PATIENCE;
    while (Date.now() < end) {
      const count = await stack.sql(`SELECT count(*) FROM error_issues WHERE name = '${type}'`).catch(() => "");
      if (count.trim() === "1") return true;
      await sleep(500);
    }
    return false;
  };

  /** Each counts as often as it is there. */
  const ofThese = (events: { uuid: string }[]) =>
    `SELECT count() FROM analytics.events FINAL WHERE event = '$exception' AND toString(uuid) IN (${events.map(({ uuid }) => `'${uuid}'`).join(", ")})`;

  /** These exceptions, and events of others meanwhile. `isKilled`: the app has to begin again with them. */
  const attack = async (what: string, exceptions: { uuid: string }[], isKilled = false) => {
    let crashes = await stack.crashes("app");
    let kills = stack.outOfMemoryKills();
    const type = `Attack-${randomUUID()}`;
    const from = performance.now();
    let left = "";
    let isOver = false;
    let refused = 0;
    let slowest = 0;
    let peak = 0;
    const others = (async () => {
      while (!isOver) {
        const { status, ms } = await send([{ event: "other", distinct_id: "b", properties: {} }]);
        if (status !== 200) refused += 1;
        slowest = Math.max(slowest, ms);
        peak = Math.max(peak, stack.usage("app").anonymousMb);
        await sleep(200);
      }
    })();
    // Each in a request of its own if they are large.
    const statuses = [];
    for (const one of exceptions.length > 10 ? [exceptions] : exceptions.map((one) => [one])) statuses.push((await send(one)).status);
    if (isKilled) {
      await stack.kill("app");
      const early = Number(await askClickHouse(ofThese(exceptions)));
      if (early === exceptions.length) problems.push(`${what}: all were stored before the kill, so it shows nothing`);
      left = `, ${exceptions.length - early} not stored yet at the kill`;
      crashes = await stack.crashes("app");
      kills = stack.outOfMemoryKills();
      await stack.ready("app", 120);
      refused = 0;
    }
    statuses.push((await send([exception(type)])).status);
    const status = statuses.find((status) => status !== 200) ?? 200;
    const isThere = await arrives(type);
    const seconds = Math.round((performance.now() - from) / 1000);
    // They may wait for their source maps a little longer than those behind them.
    let stored = 0;
    for (const end = Date.now() + PATIENCE; ; await sleep(250)) {
      stored = Number(await askClickHouse(ofThese(exceptions)));
      if (stored >= exceptions.length || Date.now() > end) break;
    }
    const all = Math.round((performance.now() - from) / 1000);
    isOver = true;
    await others;
    if (stored !== exceptions.length) problems.push(`${what}: ${stored} of ${exceptions.length} exceptions are stored`);
    const ended = (await stack.crashes("app")) - crashes;
    const killed = stack.outOfMemoryKills() - kills;
    if (status !== 200) problems.push(`${what}: the exceptions got status ${status}`);
    if (ended > 0) problems.push(`${what}: the app ended ${ended} times`);
    if (killed > 0) problems.push(`${what}: the container ran out of memory ${killed} times`);
    if (refused > 0) problems.push(`${what}: ${refused} other events were refused`);
    if (!isThere) problems.push(`${what}: an exception behind it was not stored after ${PATIENCE / 1000} s`);
    facts.push([
      `${what}, ${exceptions.length} at once`,
      `one behind them after ${isThere ? `${seconds} s` : "never"}, ${stored === exceptions.length ? `all after ${all} s` : "not all"}, app ended ${ended} times${left}, memory of the container ${Math.round(peak)} MB, slowest other event ${Math.round(slowest)} ms`,
    ]);
    return ended === 0 && isThere;
  };

  const small = (name: string, count: number) =>
    Array.from({ length: count }, () => ({ event: "$exception", distinct_id: "a", uuid: randomUUID(), properties: SMALL[name]?.() ?? {} }));
  const script = (name: string, n = 0) => exception(name, url(name, n));
  const url = (name: string, n = 0) => `http://${address}:8000/${name}/${n}.js`;
  try {
    // Otherwise nothing below would show anything.
    await attack("good", [script("good")]);
    const resolved = await stack.sql(`SELECT count(*) FROM error_symbol_sets WHERE ref = '${url("good")}' AND content_hash IS NOT NULL`);
    if (resolved.trim() !== "1") problems.push("good: its source map was not read");
    for (const name of ["nested", "deep", "flat"]) {
      if (!(await attack(name, [script(name)]))) return { problems, facts };
    }
    await attack("many", Array.from({ length: MANY }, (_, n) => script("many", n)));
    for (const name of Object.keys(SMALL)) {
      if (!(await attack(name, small(name, 8)))) return { problems, facts };
    }
    // They are in the log on the disk, and the app works on them before anything else when it starts.
    const all = Object.keys(SMALL).flatMap((name) => small(name, 2));
    await attack("a restart with all of these", all, true);
    const asked = await server.asked();
    for (const name of ["nested", "deep", "flat", "many"]) {
      if (!asked.some((path) => path.startsWith(`/${name}/`))) problems.push(`${name}: the server never asked for it`);
    }
  } finally {
    await server.stop();
  }
  return { problems, facts };
}
