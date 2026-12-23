// Only a measurement for v0.1.1: several pages with long texts opened in the same moment.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";

export default { name: "opened together", run } satisfies Case;
const [RECORDINGS, EVENTS] = [4, 100];

async function run({ stack, client, world }: Setting) {
  const facts: [string, string][] = [];
  const team = world.team.id;
  const survey = world.ids.get("surveys/{id}")!;
  const json = { "content-type": "application/json" };
  const text = "x".repeat(900_000);
  const mark = `opened ${randomUUID()}`;
  const sessions = Array.from({ length: RECORDINGS }, () => randomUUID());
  const now = Date.now() - 60_000;
  let refused = 0;
  const post = async (path: string, body: object) => {
    for (let again = 0; again < 20; again++) {
      const { status } = await client.send({ method: "POST", path, headers: json, body: JSON.stringify(body) });
      if (status === 200) return;
      await sleep(300);
    }
    refused++;
  };
  for (const session of sessions) {
    await post("/s/", [{ event: "$snapshot", properties: { token: world.team.token, distinct_id: mark, $session_id: session, $window_id: "w",
      $snapshot_data: [{ type: 4, timestamp: now, data: { href: "https://a.example/", width: 800, height: 600 } }, { type: 3, timestamp: now + 30_000, data: { source: 2, type: 2, id: 1, x: 1, y: 1 } }] } }]);
  }
  const all = sessions.flatMap((session) => Array.from({ length: EVENTS }, () => ({ event: "$pageview", timestamp: new Date(now + 1000).toISOString(), properties: { $session_id: session, $current_url: text } })));
  all.push(...Array.from({ length: EVENTS }, () => ({ event: "survey sent", properties: { $survey_id: survey, $survey_response: text } }) as never));
  let next = 0;
  await Promise.all(Array.from({ length: 10 }, async () => {
    while (next < all.length) await post("/i/v0/e/", { api_key: world.team.token, uuid: randomUUID(), distinct_id: mark, ...all[next++] });
  }));
  const count = async (sql: string) => Number(await stack.clickhouse(`${sql} FORMAT TSV`));
  let [stored, recordings] = [0, 0];
  for (const end = Date.now() + 90_000; Date.now() < end && (stored < all.length - refused || recordings < RECORDINGS); await sleep(1000)) {
    stored = await count(`SELECT count() FROM analytics.events WHERE team_id = ${team} AND distinct_id = '${mark}'`);
    recordings = await count(`SELECT uniqExact(session_id) FROM analytics.replay_blocks WHERE team_id = ${team} AND session_id IN ('${sessions.join("','")}')`);
  }
  facts.push(["opened: prepared", `${stored} of ${all.length} events, ${recordings} of ${RECORDINGS} recordings, ${refused} refused`]);
  console.log(facts.at(-1)!.join(": "));
  const page = (session: string) => `/api/projects/${team}/session_recordings/${session}/events`;
  const kinds: [string, string[]][] = [
    ["one recording", [page(sessions[0]!)]],
    ["four recordings at once", sessions.map(page)],
    ["four recordings, each twice at once", [...sessions, ...sessions].map(page)],
    ["four exports of survey answers at once", new Array(4).fill(`/api/projects/${team}/surveys/${survey}/responses/export`)],
  ];
  for (const [what, paths] of kinds) {
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    let [most, isOver] = [from, false];
    const watch = (async () => { while (!isOver) { most = Math.max(most, stack.heldMb("app").all); await sleep(20); } })();
    const answers = await Promise.all(paths.map((path) => client.send({ method: "GET", path, headers: world.owner })));
    await sleep(500);
    isOver = true;
    await watch;
    const ended = (await stack.crashes("app")) - before;
    facts.push([`opened: ${what}`, `${answers.map(({ status, text: got }) => `${status}${status === 200 && !got.includes("xxxx") ? " without the texts" : ""}`).join(", ")}, ${from.toFixed(0)} → ${most.toFixed(0)} MB${ended ? ", THE APP ENDED" : ""}, ${Math.max(...answers.map(({ ms }) => ms)).toFixed(0)} ms`]);
    console.log(facts.at(-1)!.join(": "));
    if (ended) await stack.ready("app", 60);
    await sleep(2000);
  }
  return { problems: [], facts };
}
