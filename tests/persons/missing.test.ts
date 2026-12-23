import assert from "node:assert/strict";
import { test } from "node:test";
import { missing } from "./missing.ts";

const sent = new Map([
  ["stored", { distinctId: "a", at: 10 }],
  ["before", { distinctId: "gone", at: 100 }],
  ["after", { distinctId: "gone", at: 101 }],
  ["other", { distinctId: "a", at: 20 }],
]);

test("only events of deleted persons from before the deletion may be missing", () => {
  const { allowed, lost } = missing(sent, new Set(["stored"]), new Map([["gone", 100]]));
  assert.deepEqual(allowed, ["before"]);
  assert.equal(lost.length, 2);
  assert.match(lost[0], /^after of gone, sent 1 ms after the deletion/);
  assert.match(lost[1], /^other of a, sent for a person that was not deleted/);
});

test("nothing is missing if all are stored", () => {
  assert.deepEqual(missing(sent, new Set(sent.keys()), new Map()), { allowed: [], lost: [] });
});
