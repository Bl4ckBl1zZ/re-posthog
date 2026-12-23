// node --test tools/test/lib/sampler.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

// stack.ts wants a lane, which these tests do not use.
Object.assign(process.env, { LANE: "x", LANE_DIR: "/tmp", LANE_PORT_FIRST: "22300", ...process.env });
const { growth, leaks } = await import("./sampler.ts");

const curve = (seconds: number, mb: (at: number) => number): [number, number][] =>
  Array.from({ length: seconds }, (_, at) => [at, mb(at)]);
const noise = (at: number) => ((at * 7919) % 13) - 6;

test("a leak is found", () => {
  assert(leaks(growth(curve(60, (at) => 30 + at * 0.5 + noise(at) / 3))));
  assert(leaks(growth(curve(3600, (at) => 100 + at * 0.02 + noise(at)))));
  // 8 KB per event in the quick load, 200 events a second and then 500, while the memory of the
  // start is given back.
  const quick = (at: number) => 14 + 1.6 * Math.min(at, 27) + 4 * Math.max(at - 27, 0) + (at < 20 ? 8 : 0);
  assert(leaks(growth(curve(50, quick))));
});

test("what a healthy server does is not a leak", () => {
  const cases: Record<string, (at: number) => number> = {
    flat: (at) => 100 + noise(at),
    "warm-up": (at) => 100 - 80 * Math.exp(-at / 30) + noise(at) / 3,
    "sawtooth of a batch": (at) => 60 + (at % 40) * 2,
    "one step, such as a cache that fills once": (at) => (at < 500 ? 50 : 90) + noise(at) / 3,
    "release after a peak": (at) => (at > 600 && at < 800 ? 300 : 60) + noise(at) / 3,
  };
  for (const [name, mb] of Object.entries(cases)) assert(!leaks(growth(curve(1200, mb))), name);
});

test("too few samples say nothing", () => {
  assert(!leaks(growth(curve(10, (at) => at * 100))));
});
