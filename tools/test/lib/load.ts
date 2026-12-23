// Runs the generator and the checker of tests/load.
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Accounts, Team } from "./seed.ts";
import type { Running } from "./stack.ts";

const TARGET = join(process.env.CARGO_TARGET_DIR ?? "target", "release");

export interface Segment {
  seconds: number;
  from: number;
  to: number;
}

export interface LoadReport {
  offered_events: number;
  left_out_events: number;
  acknowledged_events: number;
  open_events: number;
  acknowledged_replays: number;
  acknowledged_pairs: number;
  offered_errors: number;
  acknowledged_errors: number;
  /** Ids by kind, with `others-per-event`. */
  acknowledged_others: Record<string, string[]>;
  flags_checked: number;
  statuses: Record<string, Record<string, number>>;
  latency_of_200: Record<string, { count: number; p50_ms: number; p95_ms: number; p99_ms: number; max_ms: number }>;
  violation_count: number;
  violations: Record<string, number>;
  /** Events per second since the start: acknowledged, refused, unanswered. */
  timeline: [number, number, number][];
  started_ms: number;
  /** Requests without an answer: milliseconds since the start, path, events, why. */
  unanswered: [number, string, number, string][];
  /** Of the requests sent in each second: how many, the slowest in ms, those without a 200. */
  sent: [number, number, number][];
  /** Requests over 500 ms, at most 100,000: when they were sent, in ms since the start, path, ms. */
  slow: [number, string, number][];
  generator: { cpu_seconds: number; cpu_percent_of_one_core: number; cpu_ms_per_1000_events: number; peak_memory_mb: number };
}

interface Differences {
  visible: number;
  missing_count: number;
  doubled_count: number;
  foreign_count: number;
  stored_without_acknowledgement: number;
}

export interface CheckReport {
  ok: boolean;
  acknowledged: number;
  seconds_until_visible: number;
  events: Differences;
  replays: Differences;
  /** Events compared in full. */
  compared: number;
  /** Differences in content and persons, in words. */
  wrong_count: number;
  wrong: string[];
}

const running = new Set<ChildProcess>();
/** Ends the generator or the checker. The one who waits for it gets an error or nothing. */
export const stopTools = () => running.forEach((child) => child.kill());

function tool(name: string, args: Record<string, string | number>, env = {}): Promise<number> {
  const list = Object.entries(args).flatMap(([key, value]) => [`--${key}`, String(value)]);
  return new Promise((resolve, reject) => {
    const child = spawn(join(TARGET, name), list, { stdio: "inherit", env: { ...process.env, ...env } });
    running.add(child);
    child.on("error", reject);
    child.on("close", (code) => {
      running.delete(child);
      resolve(code ?? 2);
    });
  });
}

export async function generate(
  stack: Pick<Running, "directUrl">, team: Team, directory: string, seed: number, schedule: Segment[], more: Record<string, string | number> = {},
): Promise<LoadReport> {
  const report = join(directory, "load.json");
  const code = await tool("loadgen", {
    url: stack.directUrl, token: team.token, run: `run-${seed}`, seed, schedule: JSON.stringify(schedule),
    ledger: join(directory, "ledger.bin"), report, ...more,
  });
  if (code !== 0) throw new Error(`loadgen failed with ${code}`);
  return JSON.parse(readFileSync(report, "utf8"));
}

/** Undefined if the server could not be asked. */
export async function check(
  stack: Pick<Running, "directUrl">, accounts: Accounts, team: Team, directory: string, seed: number, settle: number, clockSeconds = 0,
): Promise<CheckReport | undefined> {
  const report = join(directory, "check.json");
  const code = await tool(
    "loadcheck",
    { url: stack.directUrl, team: team.id, token: team.token, run: `run-${seed}`, seed, ledger: join(directory, "ledger.bin"), report, settle, "clock-ms": clockSeconds * 1000 },
    { API_KEY: accounts.apiKey },
  );
  if (code > 1 || !existsSync(report)) return undefined;
  return JSON.parse(readFileSync(report, "utf8"));
}

/** Problems that make a run fail, in words. */
export function judge(load: LoadReport, checked: CheckReport | undefined, overload = false): string[] {
  const problems: string[] = [];
  if (load.acknowledged_events === 0) problems.push("no event was acknowledged");
  if (load.left_out_events > 0 && !overload) problems.push(`the generator left out ${load.left_out_events} events: too many open requests`);
  const kinds = Object.entries(load.violations).sort((a, b) => b[1] - a[1]);
  problems.push(...kinds.slice(0, 5).map(([text, count]) => `${text} (${count} times)`));
  if (kinds.length > 5) problems.push(`and ${kinds.length - 5} more kinds of rule violations`);
  if (!checked) return [...problems, "the stored events could not be checked"];
  for (const [what, found] of [["events", checked.events], ["recording uploads", checked.replays]] as const) {
    if (found.missing_count) problems.push(`${found.missing_count} acknowledged ${what} are missing`);
    if (found.doubled_count) problems.push(`${found.doubled_count} ${what} are visible more than once`);
    if (found.foreign_count) problems.push(`${found.foreign_count} ${what} have an unknown uuid`);
  }
  problems.push(...checked.wrong.slice(0, 8));
  if (checked.wrong_count > 8) problems.push(`and ${checked.wrong_count - 8} more differences, see check.json`);
  return problems;
}
