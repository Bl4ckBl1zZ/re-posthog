// Rules of exceptions and logs with many regular expressions, each of which is small to send and takes a megabyte once it
// is compiled. A member sends them, and others are in the database already, as from an older version. Neither may end the
// app, and what the stored rules are for has to be stored all the same.
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";

export default { name: "rules with many patterns", run } satisfies Case;

/** For one request, and for all stored rules together. The app has 768 MB. */
const MOST_MB = 150;
const LARGE = "\\w{20}";
const many = (count: number) => new Array(count).fill(LARGE);

async function run({ stack, client, world, look }: Setting) {
  const problems: string[] = [];
  const facts: [string, string | number][] = [];
  const team = world.team.id;
  let ended = 0;
  const errors = (count: number) => ({ filters: { type: "AND", values: [{ key: "a", type: "event", operator: "regex", value: many(count) }] } });
  const logs = (count: number) => ({ name: "many", enabled: true, rule_type: "path_drop", config: { patterns: many(count) } });
  const groups = (count: number) => ({ name: "groups", enabled: true, rule_type: "path_drop",
    config: { filter_group: { type: "OR", values: many(count).map((value) => ({ key: "message", type: "log", operator: "regex", value })) } } });
  const [ofErrors, ofLogs] = [`/api/projects/${team}/error_tracking/rules/suppression_rules`, `/api/projects/${team}/logs/sampling_rules/`];

  const post = async (path: string, body: object) => {
    const from = (await look())?.now ?? 0;
    const answer = await client.send({ method: "POST", path, headers: { ...world.owner, "content-type": "application/json" }, body: JSON.stringify(body) });
    const mb = ((await look())?.peak ?? NaN) - from;
    if (Number.isNaN(mb)) {
      ended++;
      problems.push(`${path}: one request ended the app`);
      await stack.setApp({});
    }
    return { status: answer.status, error: answer.error ?? answer.text.slice(0, 150), mb, sent: answer.sent };
  };
  for (const [name, path, body] of [
    ["exceptions, 1,000 patterns", ofErrors, errors(1000)], ["logs, 1,000 patterns", ofLogs, logs(1000)], ["logs, 250 filters", ofLogs, groups(250)],
  ] as const) {
    const { status, error, mb, sent } = await post(path, body);
    facts.push([`rule for ${name}: bytes sent / status / MB of the app`, `${sent} / ${status} / ${mb.toFixed(0)}`]);
    if (status !== 400) problems.push(`${name}: ${status} ${error}`);
    if (mb > MOST_MB) problems.push(`${name}: one request took ${mb.toFixed(0)} MB`);
  }
  // Each is small enough. Together they are not.
  const accepted: number[] = [];
  for (let n = 0; n < 6; n++) accepted.push((await post(ofErrors, errors(10))).status);
  facts.push(["six rules for exceptions with 10 patterns each: status", accepted.join(" ")]);
  if (!accepted.includes(400)) problems.push("rules are accepted without a limit for all together");

  // As stored by an older version.
  const text = (value: object) => `'${JSON.stringify(value)}'`;
  await stack.sql(`DELETE FROM error_rules WHERE team_id = ${team}; DELETE FROM logs_sampling_rules WHERE team_id = ${team};
    INSERT INTO error_rules (team_id, kind, filters, order_key) SELECT ${team}, 'suppression', ${text(errors(300).filters)}, n FROM generate_series(1, 5) n;
    INSERT INTO logs_sampling_rules (id, team_id, name, enabled, priority, rule_type, config, source)
      SELECT gen_random_uuid(), ${team}, 'many', true, n, 'path_drop', ${text(logs(90).config)}, 'logs' FROM generate_series(1, 15) n;`);
  const token = world.team.token;
  const time = `${Date.now()}000000`;
  const attribute = (key: string, value: string) => ({ key, value: { stringValue: value } });
  await look();
  const from = (await look())?.now ?? 0;
  const crashes = await stack.crashes("app");
  const mark = `rules ${randomUUID()}`;
  const sent = [
    await client.send({ method: "POST", path: "/i/v0/e/", headers: { "content-type": "application/json" }, body: JSON.stringify({ api_key: token, batch: [
      { event: "$exception", distinct_id: mark, uuid: randomUUID(), properties: { a: "x", $exception_list: [{ type: "Error", value: mark }] } }] }) }),
    await client.send({ method: "POST", path: "/i/v1/logs", headers: { authorization: `Bearer ${token}`, "content-type": "application/json" }, body: JSON.stringify({
      resourceLogs: [{ scopeLogs: [{ logRecords: [{ timeUnixNano: time, body: { stringValue: mark }, attributes: [attribute("path", "/x")] }] }] }] }) }),
  ];
  if (sent.some(({ status }) => status !== 200)) problems.push(`an exception and a log got ${sent.map(({ status }) => status).join(" and ")}`);
  const count = async () => (await stack.clickhouse(`SELECT (SELECT count() FROM analytics.events WHERE team_id = ${team} AND distinct_id = '${mark}'),
    (SELECT count() FROM analytics.logs WHERE team_id = ${team} AND body = '${mark}') FORMAT TSV`)).trim();
  let found = "";
  let peak = 0;
  for (const end = Date.now() + 60_000; Date.now() < end && found !== "1\t1"; await sleep(500)) {
    found = await count();
    peak = Math.max(peak, ((await look())?.peak ?? 0) - from);
  }
  const again = (await stack.crashes("app")) - crashes;
  if (again) problems.push(`stored rules ended the app ${again} times`);
  facts.push(["stored rules with 1,500 and 1,350 patterns: exceptions and logs stored / MB of the app / ends of the app", `${found.replace("\t", " and ")} / ${peak.toFixed(0)} / ${again}`]);
  if (found !== "1\t1") problems.push(`of one exception and one log ${found.replace("\t", " and ")} were stored within a minute`);
  if (peak > MOST_MB) problems.push(`stored rules took ${peak.toFixed(0)} MB`);
  facts.push(["requests that ended the app", ended]);
  await stack.sql(`DELETE FROM error_rules WHERE team_id = ${team}; DELETE FROM logs_sampling_rules WHERE team_id = ${team};`);
  if (again) await stack.setApp({});
  return { problems, facts };
}
