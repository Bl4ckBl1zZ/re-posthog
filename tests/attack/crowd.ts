// What anybody may ask for, asked for many times in the same moment.
import { type Accounts, seedFlags, type Sql } from "../../tools/test/lib/seed.ts";
import { type Answer, Client, type Sent } from "./client.ts";

/** Of the same request, at once. */
const MANY = 50;

export interface Crowd {
  what: string;
  /** Added by all of them, in MB. */
  mb: number;
  /** Of one answer. */
  kb: number;
  ms: number;
  statuses: string;
  /** The process ended, for lack of memory. */
  isGone: boolean;
}

const json = { "content-type": "application/json" };

/** Pages, scripts, settings and documents that need no key, and a password that takes memory on purpose. */
export function forAnybody(token: string, survey: string, shared: string, recording: string): Sent[] {
  const page = { accept: "text/html" };
  const get = (path: string, headers?: Record<string, string>): Sent => ({ method: "GET", path, headers });
  return [
    get("/api/openapi.json"),
    get("/", page),
    get("/login", page),
    get("/embedded/x", page),
    get("/static/array.js"),
    get("/static/recorder.js"),
    // Compressing takes memory for each answer.
    get("/static/array.js?gzip", { "accept-encoding": "gzip" }),
    get("/api/openapi.json?gzip", { "accept-encoding": "gzip" }),
    get(`/array/${token}/array.js`),
    get(`/array/${token}/config`),
    get(`/array/${token}/config.js`),
    get(`/surveys/?token=${token}`),
    get(`/api/surveys/?token=${token}`),
    get(`/api/early_access_features/?token=${token}`),
    get(`/api/web_experiments/?token=${token}`),
    get(`/external_surveys/${survey}`),
    get("/external_surveys/page.js"),
    get("/_preflight/"),
    get(`/api/shared/${shared}/`),
    get(`/api/shared_recordings/${recording}`),
    { method: "POST", path: "/flags/?v=2&config=true", headers: json, body: JSON.stringify({ token, distinct_id: "a" }) },
    { method: "POST", path: "/api/login/", headers: json, body: '{"email":"nobody@example.test","password":"x"}' },
  ];
}

/** The same for a project with 1,000 flags and 200 surveys, the second one of the accounts. */
export async function largeProject(stack: Sql, client: Client, accounts: Accounts): Promise<Sent[]> {
  const team = accounts.teams[1];
  const groups = Array.from({ length: 5 }, (_, index) => ({
    properties: [{ key: "plan", type: "person", operator: "exact", value: [`plan-${index}`, "a longer value"] }, { key: "email", type: "person", operator: "icontains", value: "@example.test" }],
    rollout_percentage: 20 * (index + 1),
  }));
  await seedFlags(stack, team, Array.from({ length: 1000 }, (_, index) => ({ key: `large-${index}`, filters: { groups } })));
  const headers = { ...json, authorization: `Bearer ${accounts.apiKey}` };
  const questions = Array.from({ length: 5 }, (_, index) => ({
    type: "single_choice", question: `Question ${index} ${"with more text ".repeat(10)}`, choices: Array.from({ length: 8 }, (_, choice) => `Choice ${choice}`),
  }));
  const start_date = new Date(Date.now() - 60_000).toISOString();
  const survey = async (index: number) => {
    const body = JSON.stringify({ name: `Survey ${index}`, type: "popover", questions, start_date });
    const { status, text } = await client.send({ method: "POST", path: `/api/projects/${team.id}/surveys`, headers, body });
    if (status !== 201) throw new Error(`survey ${index}: ${status} ${text.slice(0, 200)}`);
  };
  for (let index = 0; index < 200; index += 10) await Promise.all(Array.from({ length: 10 }, (_, more) => survey(index + more)));
  const get = (path: string): Sent => ({ method: "GET", path });
  const flags = (path: string): Sent => ({
    method: "POST", path, headers: json, body: JSON.stringify({ token: team.token, distinct_id: team.token, person_properties: { plan: "plan-1", email: "a@example.test" } }),
  });
  return [
    flags("/flags/?v=2&config=true&large"),
    flags("/decide/?v=3&large"),
    get(`/array/${team.token}/config`),
    get(`/array/${team.token}/config.js`),
    get(`/surveys/?token=${team.token}`),
    get(`/api/surveys/?token=${team.token}`),
    { method: "GET", path: `/api/feature_flag/local_evaluation?token=${team.token}&send_cohorts`, headers: { authorization: `Bearer ${team.secretKey}` } },
  ];
}

export async function crowd(url: string, sent: Sent, look: () => Promise<{ peak: number; now: number } | undefined>): Promise<Crowd> {
  const client = new Client(url, MANY);
  const before = await look();
  const from = performance.now();
  const answers: Answer[] = await Promise.all(Array.from({ length: MANY }, () => client.send(sent)));
  const ms = performance.now() - from;
  const after = await look();
  client.close();
  const counts = new Map<number, number>();
  for (const { status } of answers) counts.set(status, (counts.get(status) ?? 0) + 1);
  const statuses = [...counts].map(([status, count]) => `${status}: ${count}`).join(", ");
  const what = `${sent.method} ${sent.path}`;
  return { what, kb: Math.max(...answers.map(({ text }) => text.length)) / 1000, mb: before && after ? Math.max(0, after.peak - before.now) : 0, ms, statuses, isGone: !before || !after };
}
