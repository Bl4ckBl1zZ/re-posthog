// What the cases about scripts share.
import { readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { LANE, run as command, until } from "../../tools/test/lib/stack.ts";

/** scripts-server.mjs next to the app. */
export async function serve(address: string) {
  const image = readFileSync("Dockerfile", "utf8").match(/ (node:\S+) AS web$/m)?.[1];
  if (!image) throw new Error("the Dockerfile has no image with Node");
  const container = `${LANE}-attack-scripts`;
  const stop = () => command("docker", ["rm", "-f", container]).catch(() => "");
  await stop();
  await command("docker", [
    "run", "-d", "--name", container, "--label", "job=rewrite", "--label", `lane=${LANE}`, "--memory", "256m", "--read-only",
    "--user", "65532:65532", "--cap-drop", "ALL", "--network", `name=${LANE}-soak_web,ip=${address}`,
    "-v", `${realpathSync(join(import.meta.dirname, "scripts-server.mjs"))}:/server.mjs:ro`, image, "node", "/server.mjs",
  ]);
  const asked = async () => (await (await fetch(`http://${address}:8000/asked`, { signal: AbortSignal.timeout(5000) })).json()) as string[];
  await until("the server of scripts is ready", 60, async () => Array.isArray(await asked()));
  return { asked, stop };
}

/** The answer of ClickHouse next to the app. */
export const askClickHouse = (sql: string) =>
  command("docker", [
    "exec", "-i", `${LANE}-soak-clickhouse-1`, "sh", "-c",
    'exec clickhouse-client -u "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" -d analytics',
  ], sql);
