// Real SDKs against a running server, all at the same time, each with a project of
// its own. See docs/testing.md.
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { Api } from "../../tools/test/lib/api.ts";
import { app, finish, only } from "../../tools/test/lib/options.ts";
import { seedAccounts, seedFlags, type Accounts, type Team } from "../../tools/test/lib/seed.ts";
import { LANE_DIR, port, results, SERVICES, Stack } from "../../tools/test/lib/stack.ts";
import { browserClient, pages, type Version } from "./browser.ts";
import { compare } from "./compare.ts";
import { Proxy } from "./proxy.ts";
import { FLAGS, type Line } from "./scenario.ts";

interface Client {
  name: string;
  automatic: string[];
  start: (team: Team, proxy: Proxy, accounts: Accounts) => Promise<Line[]>;
}

const directory = results("sdk");
const here = import.meta.dirname;

function program(command: string, args: string[], team: Team, proxy: Proxy, accounts: Accounts): Promise<Line[]> {
  const settings = JSON.stringify({ host: proxy.url, token: team.token, secretKey: team.secretKey, personalKey: accounts.apiKey });
  return new Promise((resolve, reject) => {
    const child = spawn(command, [...args, settings], { cwd: here, timeout: 120_000 });
    let [output, errors] = ["", ""];
    child.stdout.on("data", (data) => (output += data));
    child.stderr.on("data", (data) => (errors += data));
    child.on("error", reject);
    child.on("close", () => {
      writeFileSync(join(directory, `${team.name}.txt`), `${output}\n--- stderr\n${errors}`);
      // An SDK may print something of its own.
      resolve(output.split("\n").filter((line) => line.startsWith("{")).map((line) => JSON.parse(line)));
    });
  });
}

const site = pages(port(20));
const browser = await chromium.launch();
const automatic = ["$feature_flag_called"];
const web = (version: Version, how: "npm" | "loader"): Client => ({
  name: `browser ${version} ${how}`,
  automatic: ["$feature_flag_called", "$opt_in", "$web_vitals", "$rageclick"],
  start: (team, proxy) => browserClient(browser, site.url, version, how, team, proxy),
});
const python = (version: string): Client => ({
  name: `python ${version}`,
  automatic,
  start: (...rest) => program(join(LANE_DIR, `python/posthog-${version}/bin/python`), ["clients/client.py"], ...rest),
});
const node = (version: string, name: string): Client => ({
  name: `node ${version}`,
  automatic,
  start: (...rest) => program("node", ["clients/node.mjs", name], ...rest),
});
const clients: Client[] = [
  web("1.467.13", "npm"), web("1.467.13", "loader"), web("1.150.0", "npm"), web("1.150.0", "loader"),
  node("6.13.5", "posthog-node"), node("4.18.0", "posthog-node-4"),
  python("8.21.0"), python("3.25.0"),
].filter((client) => !only || only.split(",").some((part) => client.name.includes(part)));
if (clients.length === 0) throw new Error(`no SDK matches ${only}`);

console.log(`sdk: ${clients.length} clients, results in ${directory}`);
const problems: string[] = [];
const rows: string[] = [];
const stack = await Stack.start(app);
try {
  const accounts = await seedAccounts(stack, clients.map((client) => client.name));
  // Group types get their number at first use. The flag needs to know it before.
  await stack.sql(accounts.teams.map((team) => `INSERT INTO group_types (project_id, type_index, group_type) VALUES (${team.id}, 0, 'company');`).join("\n"));
  for (const team of accounts.teams) await seedFlags(stack, team, FLAGS);
  const api = new Api(stack.url, accounts);
  await Promise.all(clients.map(async (client, index) => {
    const team = accounts.teams[index];
    const proxy = new Proxy(port(30 + index), stack.url);
    const begin = Date.now();
    let found: string[];
    let events = 0;
    try {
      const lines = await client.start(team, proxy, accounts);
      const compared = await compare(api, { name: client.name, team, proxy, lines, automatic: client.automatic });
      ({ problems: found, events } = compared);
      writeFileSync(join(directory, `${client.name}.json`), JSON.stringify({ lines, exchanges: proxy.exchanges, problems: found }, null, 1));
    } catch (error) {
      found = [error instanceof Error ? (error.stack ?? error.message) : String(error)];
    } finally {
      proxy.close();
    }
    rows.push(`${client.name.padEnd(24)} ${String(events).padStart(4)} events  ${((Date.now() - begin) / 1000).toFixed(0).padStart(3)} s  ${found.length ? `${found.length} problems` : "ok"}`);
    problems.push(...found.slice(0, 8).map((problem) => `${client.name}: ${problem}`));
    if (found.length > 8) problems.push(`${client.name}: and ${found.length - 8} more, see ${client.name}.json`);
  }));
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
} finally {
  await browser.close();
  site.close();
  await Stack.clean();
}
console.log(rows.sort().join("\n"));
finish("sdk", problems, directory);
