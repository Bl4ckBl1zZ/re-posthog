// Servers of customers after an outage: the real SDKs send much from one public address, while strangers use up the
// memory for requests. SDKs of servers try only a few times, so what is refused too often is lost.
import { fork } from "node:child_process";
import { join } from "node:path";
import { LANE_DIR, port, run } from "../../tools/test/lib/stack.ts";

/** Reserved for documentation, so it is nobody's. */
const ADDRESS = "203.0.113.5";
const ROUNDS = 2;
const EVENTS = 6000;
/** Seconds. Long, so that slow and lost can be told apart. */
const LONGEST = 600;

export interface Backend {
  name: string;
  sent: number;
  /** That the SDK gave up. */
  errors: number | string;
  statuses: Record<string, number>;
  seconds: number;
}

/** Runs both at the same time. The app has to trust one proxy, which is this one. */
export async function backends(app: string, token: string): Promise<Backend[]> {
  const python = join(LANE_DIR, "python/posthog-8.20.1/bin/python");
  const start = async (name: string, index: number, command: string, script: string): Promise<Backend> => {
    // In a process of its own, since this one is busy with the strangers.
    const own = port(80 + index);
    const proxy = fork("tests/attack/sdk/proxy.mjs", [app, String(own), ADDRESS]);
    let statuses: Record<string, number> = {};
    await new Promise<void>((resolve, reject) => {
      proxy.on("message", (message) => {
        if (message !== "ready") statuses = message as Record<string, number>;
        resolve();
      });
      proxy.on("exit", () => reject(new Error("the proxy ended")));
    });
    const from = Date.now();
    const seconds = () => Math.round((Date.now() - from) / 1000);
    try {
      const output = await run("timeout", [String(LONGEST), command, script, `http://127.0.0.1:${own}`, token, String(ROUNDS), String(EVENTS)]);
      const { errors } = JSON.parse(output.trim().split("\n").at(-1) ?? "{}");
      return { name, sent: ROUNDS * EVENTS, errors, statuses, seconds: seconds() };
    } catch (error) {
      return { name, sent: ROUNDS * EVENTS, errors: `it did not end well: ${String(error).slice(0, 300)}`, statuses, seconds: seconds() };
    } finally {
      proxy.kill();
    }
  };
  return Promise.all([
    start("node", 0, process.execPath, "tests/attack/sdk/node.mjs"),
    start("python", 1, python, "tests/attack/sdk/python.py"),
  ]);
}
