// Pages that ask much of ClickHouse without the query engine wait for their turn, an export of persons keeps no place for
// ever, and long texts of strangers do not fill the memory of correlations and paths.
import { randomUUID } from "node:crypto";
import http from "node:http";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";
import { Client } from "../client.ts";
import { askClickHouse } from "../scripts-server.ts";

export default { name: "turns", run } satisfies Case;

/** The app has 768 MB. */
const MOST_MB = 600;
const PATIENCE = 5000;
const PEOPLE = 120;
/** Of a property of a person, who may have little more in all. */
const LONG = 400_000;

async function run({ stack, client, world, quick }: Setting) {
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const say = (name: string, text: string) => {
    facts.push([name, text]);
    console.log(`${name}: ${text}`);
  };
  const project = `/api/projects/${world.team.id}`;
  const json = { "content-type": "application/json" };
  const ask = (method: string, path: string, body?: object, who = world.key) =>
    client.send({ method, path, headers: { ...who, ...json }, body: body && JSON.stringify(body) });

  // Whoever knows the public token can send these.
  const mark = randomUUID().slice(0, 8);
  const now = Date.now();
  const send = (batch: object[]) => client.send({ method: "POST", path: "/batch/", headers: json, body: JSON.stringify({ api_key: world.team.token, batch }) });
  for (let n = 0; n < PEOPLE; n++) {
    const id = `${mark}-${n}`;
    const step = (event: string, minutes: number, properties: object) => ({ event, distinct_id: id, uuid: randomUUID(), timestamp: new Date(now - 3_600_000 + minutes * 60_000).toISOString(), properties });
    const url = (page: number) => `https://a.example/${n}/${page}/${String(n % 10).repeat(200_000)}`;
    const texts = { plan: "same", long: `${n}-${"x".repeat(LONG)}` };
    for (const batch of [
      [step("$identify", 0, { $set: texts })],
      [step(`${mark}-start`, 1, {}), step("$pageview", 2, { $current_url: url(1) }), step("$pageview", 3, { $current_url: url(2) })],
      // Half of them do not get to the end, or there is nothing to compare.
      [step("$pageview", 4, { $current_url: url(3) }), step(n % 2 ? `${mark}-end` : `${mark}-other`, 5, {})],
    ]) {
      let { status } = await send(batch);
      for (let again = 0; status === 503 && again < 20; again++) {
        await sleep(500);
        ({ status } = await send(batch));
      }
      if (status !== 200) return { problems: [`turns: a batch got ${status}`], facts };
    }
  }
  const stored = () => askClickHouse(`SELECT count() FROM analytics.events WHERE team_id = ${world.team.id} AND startsWith(distinct_id, '${mark}')`);
  for (let n = 0; n < 120 && Number(await stored()) < PEOPLE * 6; n++) await sleep(500);
  say("events of strangers with long texts", `${(await stored()).trim()} of ${PEOPLE * 6}`);

  const measure = async (what: string, times: number, work: (number: number) => Promise<{ status: number; ms: number; text: string }>, right = [200]) => {
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    const databases = await stack.crashes("clickhouse");
    let [most, isOver, slowest, asked] = [from, false, 0, 0];
    const watch = (async () => {
      while (!isOver) {
        most = Math.max(most, stack.heldMb("app").all);
        await sleep(20);
      }
    })();
    // What everybody else does meanwhile.
    const others = (async () => {
      const own = new Client(stack.directUrl, 2);
      while (!isOver) {
        const sent = { api_key: world.team.token, event: "beside", distinct_id: "b" };
        const all = await Promise.all([
          own.send({ method: "POST", path: "/i/v0/e/", headers: json, body: JSON.stringify(sent) }),
          own.send({ method: "GET", path: `${project}/insights/`, headers: world.key }),
        ]);
        for (const { status, ms } of all) {
          asked++;
          slowest = Math.max(slowest, ms);
          if (status !== 200) problems.push(`turns: beside ${what} somebody got ${status}`);
        }
        await sleep(100);
      }
      own.close();
    })();
    const answers = await Promise.all(Array.from({ length: times }, (_, number) => work(number)));
    isOver = true;
    await Promise.all([watch, others]);
    const statuses: Record<number, number> = {};
    for (const { status } of answers) statuses[status] = (statuses[status] ?? 0) + 1;
    const wrong = answers.find(({ status }) => ![...right, 503].includes(status));
    if (wrong) problems.push(`turns: ${what}: ${wrong.status} ${wrong.text.slice(0, 200)}`);
    const first = answers.find(({ status }) => status !== 200);
    if (first) console.log(`${what}: one of the others: ${first.status} ${first.text.slice(0, 250)}`);
    if (!right.some((status) => statuses[status])) problems.push(`turns: ${what}: none was answered`);
    const ended = (await stack.crashes("app")) - before + (await stack.crashes("clickhouse")) - databases;
    if (ended || most > MOST_MB) problems.push(`turns: ${what}: ${most.toFixed(0)} MB, ended ${ended} times`);
    if (slowest > PATIENCE) problems.push(`turns: beside ${what} somebody waited ${(slowest / 1000).toFixed(1)} s`);
    say(what, `${times} at once: ${JSON.stringify(statuses)}, the last after ${Math.max(...answers.map(({ ms }) => ms)).toFixed(0)} ms, ${from.toFixed(0)} → ${most.toFixed(0)} MB; ${asked} requests of others, at most ${slowest.toFixed(0)} ms`);
    return answers;
  };

  const many = quick ? 40 : 100;
  await measure("previews of an action", many, (n) => ask("POST", `${project}/actions/preview`, { steps: [{ event: "$pageview", url: `/${n}/`, url_matching: "contains" }] }));
  await measure("results of surveys", many, (n) => ask("GET", `${project}/surveys/stats?include_days=true&include_per_question_stats=true&date_from=-${n + 1}d`));
  await measure("AI traces", many, (n) => ask("GET", `${project}/ai/traces/?limit=100&search=${n}`));
  await measure("AI overview", many, (n) => ask("GET", `${project}/ai/overview/?date_from=-${n + 1}d`));

  const series = [`${mark}-start`, `${mark}-end`].map((event) => ({ kind: "EventsNode", event, name: event }));
  const funnel = { kind: "FunnelsQuery", dateRange: { date_from: "-1d" }, series, funnelsFilter: {} };
  const query = (body: object) => ask("POST", `/api/environments/${world.team.id}/query/`, { query: body, refresh: "force_blocking" });
  const [found] = await measure("a correlation of long texts", 1, () => query({ kind: "FunnelCorrelationQuery", source: funnel, funnelCorrelationType: "properties", funnelCorrelationNames: ["plan", "long"] }));
  if (!found!.text.includes('"too_many_values":["long"]')) problems.push(`turns: the correlation does not leave out the long texts: ${found!.text.slice(0, 200)}`);
  // Too much is an error that says so, and not the end of the app.
  const from = stack.heldMb("app").all;
  const before = await stack.crashes("app");
  let [most, isOver] = [from, false];
  const watch = (async () => { while (!isOver) { most = Math.max(most, stack.heldMb("app").all); await sleep(20); } })();
  const paths = await query({ kind: "PathsQuery", dateRange: { date_from: "-1d" }, pathsFilter: { includeEventTypes: ["$pageview"], edgeLimit: 50 }, funnelPathsFilter: { funnelPathType: "funnel_path_between_steps", funnelSource: funnel, funnelStep: 2 } });
  isOver = true;
  await watch;
  say("paths of a funnel with long addresses", `${paths.status} ${paths.text.slice(0, 160)}, ${from.toFixed(0)} → ${most.toFixed(0)} MB`);
  if (![200, 400, 503].includes(paths.status) || most > MOST_MB || (await stack.crashes("app")) > before) problems.push(`turns: paths of a funnel with long addresses: ${paths.status}, ${most.toFixed(0)} MB`);

  // Patterns that take megabytes. A project may have only so many, so some of these may be refused.
  const pattern = (n: number) => ({ key: "a", type: "person", operator: "regex", value: `(?<=x{0,20000})${n}` });
  const flags = `${project}/feature_flags`;
  const made = await measure("flags with large patterns", 12, (n) =>
    ask("POST", flags, { key: `${mark}-large-${n}`, name: "", filters: { groups: [{ properties: [pattern(n)], rollout_percentage: 100 }] } }), [200, 201, 400]);
  await measure("flags for visitors after that", many, (n) =>
    client.send({ method: "POST", path: "/flags/?v=2", headers: json, body: JSON.stringify({ token: world.team.token, distinct_id: `v${n}`, person_properties: { a: "x1" } }) }));
  if (made.every(({ status }) => status === 400)) problems.push(`turns: no flag with large patterns was taken, so this shows nothing: ${made[0]!.text.slice(0, 200)}`);
  for (const { text } of made) {
    const { id } = JSON.parse(text) as { id?: number };
    if (id) await ask("PATCH", `${flags}/${id}`, { deleted: true });
  }

  // An export whose reader stops. 100 MB of texts are more than all buffers on the way.
  const start = () => new Promise<{ status: number; leave: () => void }>((resolve, reject) => {
    const request = http.get(`${stack.directUrl}${project}/persons/export`, { headers: world.key }, (response) => {
      response.pause();
      resolve({ status: response.statusCode ?? 0, leave: () => request.destroy() });
    });
    request.on("error", reject);
  });
  const quiet = (one: { leave: () => void }) => { try { one.leave(); } catch { /* it has ended */ } };
  const first = await start();
  const second = await start();
  say("exports of persons for one key", `the first ${first.status}, a second one beside it ${second.status}`);
  if (first.status !== 200 || second.status !== 503) problems.push(`turns: exports of persons: ${first.status}, then ${second.status}, not 200 and 503`);
  quiet(second);
  quiet(first);
  let third = await start();
  for (let n = 0; n < 40 && third.status !== 200; n++) {
    quiet(third);
    await sleep(250);
    third = await start();
  }
  if (third.status !== 200) problems.push(`turns: the place of an export whose reader has gone is still taken after 10 s: ${third.status}`);
  say("after the first reader has gone", String(third.status));
  quiet(third);
  return { problems, facts };
}
