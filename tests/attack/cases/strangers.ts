// Bodies of 64 KB, which anybody may send to the API, full of small objects that take a hundred times their text once they
// are read. All of them arrive with their last byte in the same moment, so that they are in memory together.
import net from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import type { Case, Setting } from "../case.ts";
import { Client } from "../client.ts";

export default { name: "bodies of strangers", run } satisfies Case;

/** How much the app may grow. It has 768 MB. */
const MOST_MB = 200;
const PATIENCE = 5000;
const tiny = (bytes: number) => new Array(Math.floor(bytes / 7)).fill('{"":1}').join(",");

interface Got {
  status: number;
  again: boolean;
}

async function run({ stack, client, world, quick }: Setting) {
  const problems: string[] = [];
  const facts: [string, string][] = [];
  const project = `/api/projects/${world.team.id}`;
  const json = { "content-type": "application/json" };
  const { port } = new URL(stack.directUrl);

  /** Sends all but the last byte of each, and then all last bytes, or none. */
  const flood = async (path: string, headers: string, body: string, many: number, isWhole: boolean): Promise<Got[]> => {
    const head = `POST ${path} HTTP/1.1\r\nhost: a\r\nconnection: close\r\ncontent-type: application/json\r\n${headers}content-length: ${body.length}\r\n\r\n`;
    const sockets = await Promise.all(Array.from({ length: many }, () => new Promise<{ socket: net.Socket; end: Promise<Got> }>((resolve) => {
      const socket = net.connect(Number(port), "127.0.0.1");
      let text = "";
      const end = new Promise<Got>((done) => {
        const finish = () => done({ status: Number(text.split(" ")[1] ?? 0), again: /\r\nretry-after:/i.test(text) });
        socket.on("data", (part) => (text += part.toString("latin1").slice(0, 2000)));
        socket.on("close", finish);
        socket.on("error", finish);
      });
      socket.on("connect", () => socket.write(head + body.slice(0, -1), () => resolve({ socket, end })));
      socket.on("error", () => resolve({ socket, end }));
    })));
    await sleep(300);
    if (isWhole) for (const { socket } of sockets) if (!socket.destroyed) socket.write(body.slice(-1));
    if (!isWhole) {
      await sleep(5000);
      for (const { socket } of sockets) socket.destroy();
    }
    const limit = setTimeout(() => sockets.forEach(({ socket }) => socket.destroy()), 60_000);
    const got = await Promise.all(sockets.map(({ end }) => end));
    clearTimeout(limit);
    return got;
  };

  const measure = async (what: string, isRight: (one: Got) => boolean, work: () => Promise<Got[]>) => {
    const [before, from] = [await stack.crashes("app"), stack.heldMb("app").all];
    let [most, isOver, saved, slowest] = [from, false, 0, 0];
    const watch = (async () => {
      while (!isOver) {
        most = Math.max(most, stack.heldMb("app").all);
        await sleep(10);
      }
    })();
    const member = (async () => {
      const own = new Client(stack.directUrl, 1);
      const properties = Array.from({ length: 40 }, (_, n) => ({ key: `k${n}`, value: ["v"], operator: "exact", type: "event" }));
      const query = { kind: "InsightVizNode", source: { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "$pageview" }], properties } };
      while (!isOver) {
        const answer = await own.send({ method: "POST", path: `${project}/insights/`, headers: { ...world.owner, ...json }, body: JSON.stringify({ name: "beside", query }) });
        saved++;
        slowest = Math.max(slowest, answer.ms);
        if (answer.status !== 201) problems.push(`strangers: beside ${what} a member got ${answer.status} ${answer.text.slice(0, 120)}`);
      }
      own.close();
    })();
    await sleep(300);
    const got = await work();
    await sleep(500);
    isOver = true;
    await Promise.all([watch, member]);
    const ended = Math.max(0, (await stack.crashes("app")) - before);
    const statuses: Record<number, number> = {};
    for (const { status } of got) statuses[status] = (statuses[status] ?? 0) + 1;
    const told = `${JSON.stringify(statuses)}, ${from.toFixed(0)} → ${most.toFixed(0)} MB, ${saved} insights of a member, at most ${slowest.toFixed(0)} ms${ended ? ", THE APP ENDED" : ""}`;
    facts.push([`strangers: ${what}`, told]);
    console.log(facts.at(-1)!.join(": "));
    if (ended || most - from > MOST_MB || slowest > PATIENCE || !got.every(isRight)) problems.push(`strangers: ${what}: ${told}`);
    if (got.some(({ status, again }) => status === 503 && !again)) problems.push(`strangers: ${what}: a 503 has no Retry-After`);
    if (ended) await stack.ready("app", 90);
    await sleep(1500);
  };

  const small = tiny(63_500);
  const refused = ({ status }: Got) => [400, 401, 404, 429, 503].includes(status);
  const floods: [string, string, string, string][] = [
    ["the password of a shared link", "/api/shared/nobody/unlock/", "", `{"password":[${small}]}`],
    ["a login", "/api/login/", "", `{"password":[${small}]}`],
    ["an insight with an invented key", "/api/projects/1/insights/", "authorization: Bearer phx_nobody\r\n", `{"name":"x","query":[${small}]}`],
    ["an insight without a key", "/api/projects/1/insights/", "", `{"name":"x","query":[${small}]}`],
  ];
  for (const [what, path, headers, body] of floods) {
    for (const many of quick ? [100, 800] : [100, 400, 800]) await measure(`${many} x ${what}`, refused, () => flood(path, headers, body, many, true));
  }
  const [what, path, headers, body] = floods[0]!;
  // No answer is right for them: they never end.
  await measure(`400 x ${what}, whose last byte never comes`, () => true, () => flood(path, headers, body, 400, false));
  for (const [size, place] of [[2_000_000, "insights"], [20_000_000, "cohorts"]] as const) {
    await measure(`a member with ${size / 1e6} MB for ${place}`, ({ status }) => status === 400, async () => {
      const inner = tiny(size - 100);
      const answer = await client.send({ method: "POST", path: `${project}/${place}/`, headers: { ...world.key, ...json }, body: place === "insights" ? `{"name":"x","query":[${inner}]}` : `{"name":"x","filters":[${inner}]}` });
      return [{ status: answer.status, again: "retry-after" in answer.headers }];
    });
  }
  return { problems, facts };
}
