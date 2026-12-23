// Texts that strangers send, a megabyte each, and that a member then opens: the answers of a survey, and the page addresses
// in the events of a recording. What the app holds for one page must have a limit.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";

export default { name: "large answers", run } satisfies Case;

/** Of each kind. With many more, the database refuses for its own memory. */
const EVENTS = 200;
const TOGETHER = 10;
/** For one page. The app has 768 MB. */
const MOST_MB = 300;

async function run({ stack, client, world, look }: Setting) {
  const problems: string[] = [];
  const facts: [string, string | number][] = [];
  const team = world.team.id;
  const survey = world.ids.get("surveys/{id}");
  const session = world.ids.get("session_recordings/{session_id}");
  if (!survey || !session) throw new Error(`the world has no survey (${survey}) or no recording (${session})`);
  const text = "x".repeat(900_000);
  const mark = `large ${randomUUID()}`;
  const start = (await stack.clickhouse(`SELECT toUnixTimestamp64Milli(min(first_timestamp)) FROM analytics.replay_blocks WHERE team_id = ${team} AND session_id = '${session}' FORMAT TSV`)).trim();
  // Answers count from the start of the survey, events from a day before the recording.
  const event = (of: number) => of % 2
    ? { event: "survey sent", properties: { $survey_id: survey, $survey_response: text } }
    : { event: "$pageview", timestamp: new Date(Number(start)).toISOString(), properties: { $session_id: session, $current_url: text } };
  let next = 0;
  let refused = 0;
  const send = async () => {
    while (next < 2 * EVENTS) {
      const body = JSON.stringify({ api_key: world.team.token, uuid: randomUUID(), distinct_id: mark, ...event(next++) });
      const answer = await client.send({ method: "POST", path: "/i/v0/e/", headers: { "content-type": "application/json" }, body });
      if (answer.status !== 200) refused++;
    }
  };
  await Promise.all(Array.from({ length: TOGETHER }, send));
  let stored = 0;
  for (const end = Date.now() + 90_000; Date.now() < end && stored < 2 * EVENTS - refused; await sleep(1000)) {
    stored = Number(await stack.clickhouse(`SELECT count() FROM analytics.events WHERE team_id = ${team} AND distinct_id = '${mark}' FORMAT TSV`));
  }
  facts.push(["events of 900 KB: sent / refused / stored", `${2 * EVENTS} / ${refused} / ${stored}`]);
  for (const [name, path] of [
    ["responses of a survey", `/api/projects/${team}/surveys/${survey}/responses?limit=500`],
    ["export of a survey", `/api/projects/${team}/surveys/${survey}/responses/export`],
    ["events of a recording", `/api/projects/${team}/session_recordings/${session}/events`],
  ]) {
    await look();
    const from = (await look())?.now ?? 0;
    const answer = await client.send({ method: "GET", path, headers: world.owner });
    const after = await look();
    facts.push([`${name}: status / MB of the app`, `${answer.status || answer.error} / ${after ? (after.peak - from).toFixed(0) : "the app ended"}`]);
    if (answer.status === 200 && !answer.text.includes(mark)) problems.push(`${name}: it has none of these events, so this proves nothing`);
    if (!after) {
      problems.push(`${name}: one page ended the app`);
      await stack.setApp({});
    } else if (after.peak - from > MOST_MB) problems.push(`${name}: one page took ${(after.peak - from).toFixed(0)} MB`);
  }
  return { problems, facts };
}
