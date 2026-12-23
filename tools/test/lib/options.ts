// Arguments that every suite has. tools/test/run builds the binaries.
import { existsSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";
import type { Options } from "./stack.ts";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    quick: { type: "boolean", default: false },
    standin: { type: "boolean", default: false },
    faults: { type: "string", default: "" },
    seed: { type: "string" },
    minutes: { type: "string" },
    outage: { type: "string" },
    only: { type: "string" },
    cpus: { type: "string" },
    gate: { type: "boolean", default: false },
    events: { type: "string" },
    image: { type: "string" },
  },
});

export const quick = values.quick;
export const standin = values.standin || values.faults !== "";
export const faults = values.faults;
export const only = values.only;
/** For `soak`: a built image instead of the binary. */
export const image = values.image;
export const minutes = values.minutes ? Number(values.minutes) : undefined;
/** With the optional proxy in front of the app. */
export const gate = values.gate;
/** For the whole stack in `budget`. Fewer than 2 stand for 2 slower ones. */
export const cpuLimit = values.cpus ? Number(values.cpus) : 2;
/** Events, in millions, that `budget` finds there, and `persons` instead of 15. */
export const millions = values.events ? Number(values.events) : 0;
export const profile = positionals[0];
/** Seconds that a database is away in `crash`. */
export const outage = values.outage ? Number(values.outage) : undefined;
/** Printed at the start of a run. Give it again to repeat the run. */
export const seed = values.seed ? Number(values.seed) : Date.now() % 1_000_000;

const target = join(process.env.CARGO_TARGET_DIR ?? "target", "release");
export const binary = join(target, standin ? "standin" : "analytics");
if (!image && !existsSync(binary)) throw new Error(`${binary} is missing: start this with tools/test/run`);

const scripts = "tests/sdk/node_modules/posthog-js/dist";
/** For Stack.start. */
export const app: Options = {
  binary,
  env: standin ? { FAULTS: faults } : {},
  assets: standin && existsSync(scripts) ? scripts : undefined,
};

/** Ends the process: 0 passed, 1 failed, 3 the product cannot do this yet. */
export function finish(suite: string, problems: string[], directory: string): never {
  const server = standin ? `stand-in${faults && `, faults: ${faults}`}` : "product";
  console.log(`\n${suite}: ${problems.length ? "FAILED" : "passed"} (${server}, seed ${seed})`);
  for (const problem of problems) console.log(`  - ${problem}`);
  console.log(`  results: ${directory}`);
  process.exit(problems.length ? 1 : 0);
}
