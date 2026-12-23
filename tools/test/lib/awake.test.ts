import assert from "node:assert/strict";
import { test } from "node:test";
import { AwakeClock, type Pause } from "./awake.ts";

test("a pause does not count, and is told", () => {
  let time = 1_000_000;
  const told: Pause[] = [];
  const clock = new AwakeClock((pause) => told.push(pause), () => time);
  const pass = (seconds: number) => {
    time += seconds * 1000;
    clock.tick();
  };
  pass(1);
  pass(10); // Only busy.
  assert.equal(clock.now(), 11);
  time += 3600_000;
  assert.equal(clock.now(), 11, "also before it was noticed");
  clock.tick();
  assert.deepEqual(told, [{ at: 11, seconds: 3600 }]);
  pass(2);
  time -= 5000; // Set back.
  clock.tick();
  pass(1);
  assert.equal(clock.now(), 14);
  assert.equal(clock.pauses.length, 1);
  clock.end();
});
