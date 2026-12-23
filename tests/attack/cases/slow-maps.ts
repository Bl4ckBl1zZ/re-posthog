// Projects whose servers of source maps never answer. Exceptions that name them wait, and nothing else may:
// everybody can open a project, or knows the token of one.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { seedAccounts } from "../../../tools/test/lib/seed.ts";
import type { Case, Setting } from "../case.ts";
import { askClickHouse, serve } from "../scripts-server.ts";

const HOSTILE = 5;
const EACH = 60;
const PER_SECOND = 500;
const SECONDS = 45;
/** They are stored without source code after 5 minutes. */
const PATIENCE = 420_000;

export default { name: "slow-maps", run } satisfies Case;

async function run({ stack, client, world, host }: Setting) {
  const problems: string[] = [];
  const facts: [string, string | number][] = [];
  const address = host.replace(/\.\d+$/, ".200");
  await stack.setApp({ ALLOWED_PRIVATE_HOSTS: address });
  const server = await serve(address);
  const { teams } = await seedAccounts(stack, [...Array.from({ length: HOSTILE }, (_, n) => `slow-${n}`), "honest"]);
  const honest = teams[HOSTILE];

  const send = async (token: string, batch: object[]) => {
    const { status } = await client.send({
      method: "POST", path: "/batch/", headers: { "content-type": "application/json" }, body: JSON.stringify({ api_key: token, batch }),
    });
    if (status !== 200) problems.push(`a batch got status ${status}`);
  };
  const exception = (path: string) => ({
    event: "$exception", distinct_id: "a", uuid: randomUUID(),
    properties: {
      $exception_list: [{
        type: "Slow", value: "made up",
        stacktrace: { type: "raw", frames: [{ platform: "web:javascript", filename: `http://${address}:8000/${path}.js`, function: "a", lineno: 1, colno: 1, in_app: true }] },
      }],
    },
  });
  const count = async (sql: string) => Number(await askClickHouse(sql));

  /** Ordinary events of another project: how long each batch takes until a query shows it, in ms. */
  const ordinary = async () => {
    const event = `ordinary-${randomUUID()}`;
    const [batches, every] = [SECONDS * 5, 200];
    const sent: number[] = [];
    const seen: number[] = [];
    const watching = (async () => {
      const end = Date.now() + SECONDS * 1000 + 120_000;
      while (seen.length < batches && Date.now() < end) {
        const asked = performance.now();
        const last = await count(`SELECT max(toInt64OrZero(distinct_id)) FROM analytics.events WHERE event = '${event}'`);
        while (seen.length < last) seen.push(asked);
        await sleep(100);
      }
    })();
    const from = performance.now();
    const sending = [];
    for (let n = 1; n <= batches; n++) {
      sent.push(performance.now());
      sending.push(send(world.team.token, Array.from({ length: (PER_SECOND * every) / 1000 }, () => ({ event, distinct_id: String(n), uuid: randomUUID(), properties: {} }))));
      await sleep(Math.max(0, from + n * every - performance.now()));
    }
    await Promise.all(sending);
    await watching;
    const stored = await count(`SELECT count() FROM analytics.events FINAL WHERE event = '${event}'`);
    if (stored !== SECONDS * PER_SECOND) problems.push(`${stored} of ${SECONDS * PER_SECOND} ordinary events are there`);
    const waits = seen.map((at, n) => at - sent[n]).sort((a, b) => a - b);
    const at = (part: number) => Math.round(waits[Math.min(waits.length - 1, Math.floor(waits.length * part))] ?? Infinity);
    return { half: at(0.5), most: at(0.99), last: at(1) };
  };

  try {
    const alone = await ordinary();
    const slow = teams.slice(0, HOSTILE).map((team) => ({ team, events: Array.from({ length: EACH }, (_, n) => exception(`slow/${team.id}-${n}`)) }));
    const start = performance.now();
    const attacking = (async () => {
      // A little at a time, so that there are always new ones.
      for (let n = 0; n < EACH; n += 4) {
        await Promise.all(slow.map(({ team, events }) => send(team.token, events.slice(n, n + 4))));
        await sleep(2000);
      }
    })();
    await sleep(3000);
    const fine = exception("good/honest");
    const honestFrom = performance.now();
    await send(honest.token, [fine]);
    const honestWait = (async () => {
      while (performance.now() - honestFrom < PATIENCE) {
        if (await count(`SELECT count() FROM analytics.events WHERE event = '$exception' AND uuid = '${fine.uuid}'`)) return performance.now() - honestFrom;
        await sleep(250);
      }
      problems.push("the exception of an honest project was not stored");
      return Infinity;
    })();
    const beside = await ordinary();
    await attacking;
    const waiting = await stack.sql(`SELECT count(*) FROM error_symbol_sets WHERE ref LIKE 'http://${address}:8000/slow/%'`);

    const ids = slow.flatMap(({ events }) => events.map(({ uuid }) => `'${uuid}'`)).join(", ");
    const found = () => askClickHouse(`SELECT count(), uniqExact(uuid) FROM analytics.events FINAL WHERE event = '$exception' AND uuid IN (${ids}) FORMAT TSV`);
    const left = HOSTILE * EACH - Number((await found()).split("\t")[1]);
    if (left === 0) problems.push("all exceptions were stored at once, so none has waited and this shows nothing");
    const wanted = `${HOSTILE * EACH}\t${HOSTILE * EACH}`;
    let now = "";
    while (performance.now() - start < PATIENCE && (now = (await found()).trim()) !== wanted) await sleep(2000);
    if (now !== wanted) problems.push(`of ${HOSTILE * EACH} exceptions that waited, there are (all, different): ${now}`);
    const isResolved = await stack.sql(`SELECT count(*) FROM error_symbol_sets WHERE ref LIKE '%/good/honest.js' AND content_hash IS NOT NULL`);
    if (isResolved.trim() !== "1") problems.push("the exception of an honest project came without its source map");

    // Within what one more round of the ingestion takes.
    if (beside.most > alone.most + 1500) problems.push(`ordinary events take ${beside.most} ms instead of ${alone.most} ms`);
    const text = ({ half, most, last }: typeof alone) => `half within ${half} ms, 99 % within ${most} ms, the slowest ${last} ms`;
    facts.push(
      ["ordinary events until a query shows them, alone", text(alone)],
      [`beside ${HOSTILE} projects with ${EACH} exceptions each`, text(beside)],
      ["exceptions that still waited after that", `${left} of ${HOSTILE * EACH}, known addresses ${waiting.trim()}`],
      ["all of them stored after", `${Math.round((performance.now() - start) / 1000)} s`],
      ["the exception of an honest project, with its source map", `${Math.round((await honestWait) / 100) / 10} s`],
    );
  } finally {
    await server.stop();
  }
  return { problems, facts };
}
