// Small objects take a hundred times their text once they are read. Here they are stored already, one after the other so
// that storing is no test, and pages and flags read them again: persons, groups, a cohort, events and an issue.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";

export default { name: "stored trees", run } satisfies Case;

const MANY = 14;
/** While two pages of one kind are read. The app has 768 MB. */
const MOST_MB = 350;
const MARK = "$too_large_to_show";
const tiny = (bytes: number) => `{"a":[${new Array(Math.floor(bytes / 7)).fill('{"":1}').join(",")}]}`;

async function run({ stack, client, world }: Setting) {
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const team = world.team.id;
  const project = `/api/projects/${team}`;
  const json = { "content-type": "application/json" };
  const mark = randomUUID().slice(0, 8);
  const ask = (method: string, path: string, body?: object) => client.send({ method, path, headers: { ...world.key, ...json }, body: body && JSON.stringify(body) });
  const count = async (sql: string) => Number(await stack.clickhouse(`${sql} FORMAT TSV`));
  const until = async (what: string, wanted: number, sql: string) => {
    for (let n = 0; n < 120; n++) {
      if ((await count(sql)) >= wanted) return true;
      await sleep(250);
    }
    problems.push(`trees: ${what} are not stored after 30 s`);
    return false;
  };
  const send = async (event: string, id: string, properties: string) => {
    const uuid = randomUUID();
    const body = `{"api_key":"${world.team.token}","event":"${event}","distinct_id":"${id}","uuid":"${uuid}","properties":${properties}}`;
    const { status } = await client.send({ method: "POST", path: "/i/v0/e/", headers: json, body });
    if (status !== 200) problems.push(`trees: an event got ${status}`);
    return uuid;
  };
  const stored = (uuids: string[]) => `SELECT uniqExact(uuid) FROM analytics.events WHERE team_id = ${team} AND uuid IN ('${uuids.join("','")}')`;

  // One at a time, and each stored before the next.
  const people = Array.from({ length: MANY }, (_, number) => `${mark}-${number}`);
  for (const [number, id] of people.entries()) {
    for (const uuid of [
      await send("a", id, `{"$set":${tiny(600_000)}}`),
      await send("$groupidentify", id, `{"$group_type":"company","$group_key":"${id}","$group_set":${tiny(600_000)}}`),
    ]) if (!(await until(`person and group ${number}`, 1, stored([uuid])))) return { problems, facts };
  }
  const pages: string[] = [];
  const issues: string[] = [];
  for (let n = 0; n < 10; n++) {
    pages.push(await send("tree", `${mark}-events`, tiny(740_000)));
    if (!(await until(`event ${n}`, 1, stored([pages.at(-1)!])))) return { problems, facts };
    issues.push(await send("$exception", `${mark}-events`, `{"$exception_list":[{"type":"Tree","value":"${mark}"}],"tree":${tiny(700_000)}}`));
    if (!(await until(`exception ${n}`, 1, stored([issues.at(-1)!])))) return { problems, facts };
  }
  const issue = (await stack.sql(`SELECT id FROM error_issues WHERE team_id = ${team} AND description = '${mark}' LIMIT 1`)).trim();
  const persons = (await stack.sql(`SELECT p.uuid FROM persons p JOIN person_distinct_ids d ON d.person_id = p.id WHERE d.team_id = ${team} AND d.distinct_id LIKE '${mark}-%'`)).trim().split("\n");
  const made = await ask("POST", `${project}/cohorts`, { name: `${mark} trees`, is_static: true });
  const cohort = (JSON.parse(made.text) as { id?: number }).id;
  const added = await ask("PATCH", `${project}/cohorts/${cohort}/add_persons_to_static_cohort`, { person_ids: persons });
  if (made.status !== 201 || added.status >= 300) problems.push(`trees: no cohort: ${made.status}, ${added.status} ${added.text.slice(0, 200)}`);
  await sleep(3000);

  const measure = async (what: string, times: number, work: (number: number) => Promise<{ status: number; ms: number; text: string }>, right: number[], wanted?: RegExp) => {
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    let [most, isOver] = [from, false];
    const watch = (async () => {
      while (!isOver) {
        most = Math.max(most, stack.heldMb("app").all);
        await sleep(20);
      }
    })();
    const answers = await Promise.all(Array.from({ length: times }, (_, number) => work(number)));
    isOver = true;
    await watch;
    const ended = Math.max(0, (await stack.crashes("app")) - before);
    const statuses: Record<number, number> = {};
    for (const { status } of answers) statuses[status] = (statuses[status] ?? 0) + 1;
    const marked = answers[0]!.text.split(MARK).length - 1;
    const told = `${times} at once: ${JSON.stringify(statuses)}, ${from.toFixed(0)} → ${most.toFixed(0)} MB, ${marked} marked as too large, ${Math.max(...answers.map(({ ms }) => ms)).toFixed(0)} ms${ended ? ", THE APP ENDED" : ""}`;
    facts.push([`trees: ${what}`, told]);
    console.log(facts.at(-1)!.join(": "));
    const wrong = answers.find(({ status }) => !right.includes(status));
    if (wrong || ended || most > MOST_MB) problems.push(`trees: ${what}: ${told} ${wrong ? wrong.text.slice(0, 200) : ""}`);
    // An empty page would show nothing.
    if (wanted && !answers.some(({ text }) => wanted.test(text))) problems.push(`trees: ${what}: none of these is in the answer, so this shows nothing: ${answers[0]!.text.slice(0, 200)}`);
    if (ended) await stack.ready("app", 90);
  };
  const query = (body: object) => ask("POST", `/api/environments/${team}/query/`, { query: body, refresh: "force_blocking" });
  const some = new RegExp(`${mark}-\\d`);
  await measure("persons", 2, () => ask("GET", `${project}/persons?limit=100`), [200], some);
  await measure("groups", 2, () => ask("GET", `${project}/groups?group_type_index=0`), [200], some);
  await measure("persons of a cohort", 2, () => ask("GET", `${project}/cohorts/${cohort}/persons`), [200], some);
  await measure("events", 2, () => query({ kind: "EventsQuery", select: ["*"], event: "tree", after: "-1d", limit: 100 }), [200], new RegExp(pages[0]!));
  await measure("events of an issue", 2, () => ask("POST", `${project}/error_tracking/issues/${issue}/events`, {}), [200], new RegExp(issues.join("|")));

  const flag = await ask("POST", `${project}/feature_flags`, { key: `${mark}-tree`, name: "", filters: { groups: [{ properties: [{ key: "b", type: "person", operator: "is_not_set", value: "is_not_set" }], rollout_percentage: 100 }] } });
  if (flag.status !== 201) problems.push(`trees: no flag: ${flag.status} ${flag.text.slice(0, 200)}`);
  await sleep(1000);
  const flags = (id: string) => client.send({ method: "POST", path: "/flags/?v=2", headers: json, body: JSON.stringify({ token: world.team.token, distinct_id: id }) });
  await measure("flags of one large person", 30, () => flags(people[0]!), [200, 503]);
  await measure("flags of an ordinary person after that", 1, () => flags("ordinary"), [200], new RegExp(`${mark}-tree`));
  return { problems, facts };
}
