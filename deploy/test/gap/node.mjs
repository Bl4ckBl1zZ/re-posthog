// posthog-node with its own settings, ten events a second through each address.
// Usage: node.mjs <token> <file> <name>=<url>...
import { appendFileSync } from "node:fs";
import { createRequire } from "node:module";
const { PostHog } = createRequire(process.env.SDK_DIR + "/")("posthog-node");
const [token, file, ...ways] = process.argv.slice(2);
let stop = false;
process.on("SIGTERM", () => (stop = true));
await Promise.all(ways.map(async (way) => {
  const [name, url] = [way.slice(0, way.indexOf("=")), way.slice(way.indexOf("=") + 1)];
  const client = new PostHog(token, { host: url, flushAt: 5, flushInterval: 500 });
  client.on("error", () => appendFileSync(file, `error ${name}-node ${Date.now()}\n`));
  for (let n = 0; !stop; n++) {
    client.capture({ distinctId: `node-${n}`, event: "gap", properties: { way: `${name}-node`, n } });
    appendFileSync(file, `sent ${name}-node ${n} ${Date.now()}\n`);
    await new Promise((done) => setTimeout(done, 100));
  }
  await client.shutdown(30_000).catch(() => {});
}));
process.exit(0);
