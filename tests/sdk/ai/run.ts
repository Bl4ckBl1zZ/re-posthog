// The AI wrappers of the real SDKs, and OpenTelemetry, against a stand-in for the models
// and a running server. See docs/testing.md.
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { inspect, isDeepStrictEqual } from "node:util";
import { Api, type StoredEvent } from "../../../tools/test/lib/api.ts";
import { app, finish, only } from "../../../tools/test/lib/options.ts";
import { seedAccounts, type Team } from "../../../tools/test/lib/seed.ts";
import { LANE_DIR, port, results, SERVICES, Stack } from "../../../tools/test/lib/stack.ts";
import { compareEvent, settledEvents } from "../compare.ts";
import { Proxy, type WireEvent } from "../proxy.ts";
import { ANSWER, models } from "./models.ts";

interface Expected {
  event: string;
  trace: string;
  properties: Record<string, unknown>;
  tool?: boolean;
  image?: boolean;
  large?: boolean;
  error?: boolean;
  /** Has no text to look for. */
  silent?: boolean;
}

const directory = results("sdk-ai");
const python = join(LANE_DIR, "python/ai/bin/python");
const clients = [
  { name: "node wrappers", command: ["node", "clients/wrappers.mjs"], otel: false },
  { name: "python wrappers", command: [python, "clients/wrappers.py"], otel: false },
  { name: "node otel", command: ["node", "clients/otel.mjs"], otel: true },
  { name: "python otel", command: [python, "clients/otel.py"], otel: true },
].filter((client) => !only || only.split(",").some((part) => client.name.includes(part)));

function program([command, ...args]: string[], name: string, settings: object): Promise<Record<string, any>[]> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, [...args, JSON.stringify(settings)], { cwd: import.meta.dirname, timeout: 120_000 });
    const [output, errors]: Buffer[][] = [[], []];
    child.stdout.on("data", (data) => output.push(data));
    child.stderr.on("data", (data) => errors.push(data));
    child.on("error", reject);
    child.on("close", () => {
      const text = Buffer.concat(output).toString();
      writeFileSync(join(directory, `${name}.txt`), `${text}\n--- stderr\n${Buffer.concat(errors)}`);
      resolve(text.split("\n").filter((line) => line.startsWith("{")).map((line) => JSON.parse(line)));
    });
  });
}

const show = (value: unknown) => (JSON.stringify(value) ?? "nothing").slice(0, 160);

/** Everything of `wanted` is in `value`. Prices are sums of fractions. */
function has(value: any, wanted: any): boolean {
  if (typeof wanted === "number") return typeof value === "number" && Math.abs(value - wanted) < 1e-10;
  if (wanted === null) return value === null || value === undefined;
  if (typeof wanted === "object") return Object.entries(wanted).every(([key, one]) => has(value?.[key], one));
  return isDeepStrictEqual(value, wanted);
}

function check(expected: Expected, stored: StoredEvent[], otel: boolean): string[] {
  const label = `${expected.trace} ${expected.event}`;
  // The SDK of Anthropic sends spans too, without what was said.
  const found = stored.filter((one) => one.event === expected.event && one.properties.case === expected.trace && (!otel || expected.error || one.properties.$ai_input));
  if (found.length !== 1) return [`${label}: ${found.length} events instead of one`];
  const [{ properties, distinct_id }] = found;
  const problems: string[] = [];
  const wrong = (text: string) => problems.push(`${label}: ${text}`);
  if (distinct_id !== "ai-user") wrong(`belongs to ${distinct_id}`);
  if (!otel && properties.$ai_trace_id !== expected.trace) wrong(`has the trace ${show(properties.$ai_trace_id)}`);
  if (!otel && !isDeepStrictEqual(properties.$groups, { company: "acme" })) wrong(`has the groups ${show(properties.$groups)}`);
  for (const [name, value] of Object.entries(expected.properties)) {
    if (!has(properties[name], value)) wrong(`${name} is ${show(properties[name])}, expected ${show(value)}`);
  }
  const input = JSON.stringify(properties.$ai_input) ?? "";
  const output = JSON.stringify(properties.$ai_output_choices) ?? "";
  if (expected.error && !String(JSON.stringify(properties.$ai_error)).includes("missing")) wrong(`$ai_error is ${show(properties.$ai_error)}`);
  if (expected.silent) return problems;
  const question = expected.image ? "What is this?" : expected.large ? "Many words 😀" : "Hello";
  if (!input.includes(question)) wrong(`$ai_input is ${show(properties.$ai_input)}`);
  if (typeof properties.$ai_input === "string") wrong("$ai_input is a text and not a list");
  if (expected.tool) {
    if (!output.includes("weather") || !output.includes("Berlin")) wrong(`$ai_output_choices is ${show(properties.$ai_output_choices)}`);
    if (properties.$ai_tools_called !== "weather") wrong(`$ai_tools_called is ${show(properties.$ai_tools_called)}`);
  } else if (!output.includes(ANSWER)) wrong(`$ai_output_choices is ${show(properties.$ai_output_choices)}`);
  if (expected.image && input.length > 10_000) wrong(`the image is stored, ${input.length} characters`);
  if (expected.large && input.length < 1_000_000) wrong(`only ${input.length} characters of the prompt are left`);
  return problems;
}

/** What the server adds to an AI event or writes in another way. */
const ENRICHED = /^\$ai_(.*_cost_usd|cost_.*|model_cost_.*|tools_called|tool_call_count|usage|cache_reporting_exclusive|.*error.*|temperature|max_tokens|stream|total_tokens)/;

console.log(`sdk-ai: ${clients.length} clients, results in ${directory}`);
const problems: string[] = [];
const rows: string[] = [];
const stack = await Stack.start(app);
const provider = models(port(20));
try {
  const accounts = await seedAccounts(stack, clients.map((client) => client.name));
  const api = new Api(stack.url, accounts);
  await Promise.all(clients.map(async (client, index) => {
    const team: Team = accounts.teams[index];
    const proxy = new Proxy(port(30 + index), stack.url);
    const found: string[] = [];
    let stored: StoredEvent[] = [];
    try {
      const lines = await program(client.command, client.name, { host: proxy.url, token: team.token, models: provider.url });
      if (!lines.some((line) => line.done)) found.push(`the client program did not finish, see ${client.name}.txt`);
      const sent = new Map<string, WireEvent>();
      for (const exchange of proxy.captures) {
        if (exchange.status !== 200) found.push(`${exchange.path} answered ${exchange.status}`);
        for (const event of exchange.events) sent.set(event.id, event);
      }
      // Spans have no uuid of their own here, so their number has to do.
      const expected = lines.filter((line) => line.expect).length;
      stored = await settledEvents(api, team, new Set(sent.keys()), Math.max(sent.size, expected));
      for (const one of stored) {
        const wire = sent.get(one.uuid);
        if (wire) found.push(...compareEvent(wire, one, 0).filter((text) => !ENRICHED.test(text.split("property ")[1] ?? "")));
        else if (!client.otel) found.push(`${one.event} ${one.uuid} is stored but was not sent`);
      }
      for (const { expect } of lines) if (expect) found.push(...check(expect, stored, client.otel));
      // The trace as the product shows it.
      const traces = Map.groupBy(stored.filter((one) => one.properties.$ai_trace_id), (one) => String(one.properties.$ai_trace_id));
      for (const [traceId, events] of traces) {
        const { results: [trace] } = await api.run(team, { kind: "TraceQuery", traceId });
        // The event of the trace itself is not in the list.
        const inside = events.filter((one) => one.event !== "$ai_trace").length;
        if (trace?.events.length !== inside) found.push(`trace ${traceId} shows ${trace?.events.length} of ${inside} events`);
      }
      const listed = await api.run(team, { kind: "TracesQuery", limit: 100 });
      if (listed.results.length !== traces.size) found.push(`${listed.results.length} of ${traces.size} traces are listed`);
    } catch (error) {
      found.push(inspect(error));
    } finally {
      proxy.close();
      writeFileSync(join(directory, `${client.name}.json`), JSON.stringify({ exchanges: proxy.captures, stored, problems: found }));
    }
    rows.push(`${client.name.padEnd(16)} ${String(stored.length).padStart(3)} events  ${found.length ? `${found.length} problems` : "ok"}`);
    problems.push(...found.slice(0, 40).map((problem) => `${client.name}: ${problem}`));
    if (found.length > 40) problems.push(`${client.name}: and ${found.length - 40} more, see ${client.name}.json`);
  }));
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
} finally {
  provider.close();
  await Stack.clean();
}
console.log(rows.sort().join("\n"));
finish("sdk-ai", problems, directory);
