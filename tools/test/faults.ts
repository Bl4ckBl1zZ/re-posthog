// Proves the tools: a correct stand-in must pass every quick suite, and each fault
// must be found, for the right reason. All cases take about 20 minutes; `--cases 0,1`
// runs some of them, by their place in the list below, and PART=1/4 a quarter of them.
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { share } from "./lib/part.ts";
import { results } from "./lib/stack.ts";

interface Case {
  suite: string[];
  faults?: string;
  /** What the suite must report. */
  finds?: RegExp;
  why: string;
}

const load = ["tests/load/run.ts", "quick"];
const overload = ["tests/load/run.ts", "overload", "--minutes", "1"];
const crash = ["tests/crash/run.ts", "--quick"];
const sdk = ["tests/sdk/run.ts"];
const e2e = ["tests/e2e/run.ts"];

const CASES: Case[] = [
  { suite: load, why: "correct server" },
  { suite: overload, why: "correct server sheds load" },
  { suite: crash, why: "correct server" },
  { suite: sdk, why: "correct server" },
  { suite: e2e, why: "correct server" },
  { suite: load, faults: "lose=10000", finds: /^\s+- 1 acknowledged events are missing/m, why: "loses one event in 10,000" },
  { suite: load, faults: "twice=1234", finds: /^\s+- 1 events are visible more than once/m, why: "stores one event twice" },
  { suite: load, faults: "wrong_flag=lt-user-7", finds: /lt-half for lt-user-7 is/, why: "wrong flag for one user" },
  { suite: load, faults: "leak=8000", finds: /memory grows steadily/, why: "memory grows by 8 KB per event" },
  { suite: load, faults: "empty_query", finds: /acknowledged events are missing/, why: "query API answers nothing" },
  { suite: overload, faults: "status_429", finds: /429, on which browsers drop/, why: "429 instead of 503 under overload" },
  { suite: crash, faults: "status_429", finds: /429, on which browsers drop/, why: "429 instead of 503 on a full disk" },
  { suite: [...crash, "--only", "kill-app"], faults: "ack_before_store", finds: /acknowledged events are missing/, why: "acknowledges before storing" },
  { suite: [...crash, "--only", "power-cut"], faults: "ack_before_fsync", finds: /acknowledged events are missing/, why: "acknowledges before fsync" },
  { suite: ["tests/crash/run.ts", "--only", "kill-postgres", "--minutes", "1"], faults: "wait_for_postgres", finds: /with events or recordings took longer than 1000 ms/, why: "events wait for Postgres" },
  { suite: sdk, faults: "lose=200", finds: /was accepted but is missing/, why: "loses one event in 200" },
  { suite: sdk, faults: "twice=300", finds: /is visible 2 times/, why: "stores one event twice" },
  { suite: sdk, faults: "wrong_flag=flag-user-3", finds: /flag half \(server\) for flag-user-3 is/, why: "wrong flag for one user" },
];

const { values } = parseArgs({ options: { seed: { type: "string", default: "1" }, only: { type: "string" }, cases: { type: "string" } } });
const directory = results("faults");
const rows: string[] = [];
let failed = 0;
const numbers = values.cases?.split(",").map(Number);
/** Seconds, as measured. */
const timeOf = ({ suite, faults }: Case) => (suite === overload ? 260 : suite === crash ? 330 : suite === sdk ? 55 : suite === e2e ? 10 : faults ? 115 : 60);
const chosen = share(CASES.filter((_, index) => !numbers || numbers.includes(index)).filter((one) => !values.only || `${one.suite.join(" ")} ${one.faults ?? "none"}`.includes(values.only)), timeOf);
for (const [index, { suite, faults, finds, why }] of chosen.entries()) {
  const begin = Date.now();
  const args = [...suite, "--standin", "--seed", values.seed, ...(faults ? [`--faults=${faults}`] : [])];
  const { code, output } = await new Promise<{ code: number; output: string }>((resolve) => {
    // The cases themselves are whole.
    const child = spawn("node", args, { env: { ...process.env, PART: "" } });
    let output = "";
    child.stdout.on("data", (data) => (output += data));
    child.stderr.on("data", (data) => (output += data));
    child.on("close", (code) => resolve({ code: code ?? 1, output }));
  });
  writeFileSync(join(directory, `${String(index).padStart(2, "0")}.txt`), `${args.join(" ")}\n\n${output}`);
  // The list of problems comes after the verdict.
  const verdict = output.slice(output.lastIndexOf(": FAILED") + 1);
  const right = finds ? code === 1 && finds.test(verdict) : code === 0;
  if (!right) failed++;
  const said = verdict.match(/^\s+- (.*)$/m)?.[1] ?? "";
  const name = suite[0].split("/")[1] + (suite === overload ? " overload" : "");
  rows.push(`| ${right ? "ok" : "**WRONG**"} | ${name} | ${why} | ${finds ? "must fail" : "must pass"} | ${code === 0 ? "passed" : `failed: ${said.slice(0, 110)}`} | ${Math.round((Date.now() - begin) / 1000)} |`);
  console.log(rows.at(-1));
  // All that comes back from a VM is the output.
  if (!right) console.log(output.split("\n").slice(-60).map((line) => line.slice(0, 400)).join("\n"));
}
const table = ["| | Suite | Server | Wanted | Result | s |", "|---|---|---|---|---|---|", ...rows, ""].join("\n");
writeFileSync(join(directory, "report.md"), table);
console.log(`\n${chosen.length - failed} of ${chosen.length} as wanted, results in ${directory}`);
process.exit(failed || chosen.length === 0 ? 1 : 0);
