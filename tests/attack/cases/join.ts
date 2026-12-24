// SQL that would take hours: it has to end with an answer at the limit of the product, and others go on.
import type { Case, Setting } from "../case.ts";

export default { name: "a large join", run } satisfies Case;

/** The limit is 60 s. */
const LATEST = 70_000;

async function run({ client, world }: Setting) {
  const ask = (query: string) => client.send({
    method: "POST", path: `/api/environments/${world.team.id}/query/`, headers: { ...world.key, "content-type": "application/json" },
    body: JSON.stringify({ query: { kind: "HogQLQuery", query }, refresh: "force_blocking" }),
  });
  const long = await ask("SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a) AS x CROSS JOIN (SELECT arrayJoin(range(1000000)) AS b) AS y");
  const after = await ask("SELECT 1");
  const said = `${long.status} after ${Math.round(long.ms)} ms: ${long.error ?? long.text.slice(0, 200)}; an ordinary query after it ${after.status} in ${Math.round(after.ms)} ms`;
  console.log(`join: ${said}`);
  const problems: string[] = [];
  if (long.status !== 400 || long.ms > LATEST) problems.push(`a large join: ${said}`);
  if (after.status !== 200) problems.push(`after a large join an ordinary query is answered with ${after.status}`);
  return { problems, facts: [["a large join", said]] as [string, string][] };
}
