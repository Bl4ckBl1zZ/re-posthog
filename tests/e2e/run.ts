// Starts the built binary with new databases and runs the Playwright tests on it.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, globSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { app, finish, only, quick, standin } from "../../tools/test/lib/options.ts";
import { part, share } from "../../tools/test/lib/part.ts";
import { results, SERVICES, Stack } from "../../tools/test/lib/stack.ts";
import { secondsOf } from "./times.ts";

const directory = results("e2e");
const playwright = "node_modules/.bin/playwright";

interface Suite { title: string; file: string; suites?: Suite[]; specs: { title: string; file: string }[] }

/** Playwright passes if a list fits no test. */
let expected = 0;

/** A file with the tests of this part. The set-up belongs to each of them. */
function ownTests(): string {
  const options = { cwd: import.meta.dirname, encoding: "utf8", maxBuffer: 1e8, env: { ...process.env, E2E_RESULTS: directory } } as const;
  const files = (JSON.parse(execFileSync(playwright, ["test", "--list", "--reporter=json"], options)) as { suites: Suite[] }).suites;
  const all = new Map<string, number>();
  const collect = (suite: Suite, above: string[]) => {
    for (const spec of suite.specs) all.set([spec.file, ...above, spec.title].join(" › "), secondsOf(spec.title));
    for (const inner of suite.suites ?? []) collect(inner, [...above, inner.title]);
  };
  for (const file of files) collect(file, []);
  const isSetup = (test: string) => test.startsWith("setup.spec.ts") || test.includes("/setup.spec.ts");
  const tests = [...all.keys()].filter((test) => !isSetup(test));
  const own = share(tests, (test) => all.get(test) ?? 0);
  console.log(`e2e: part ${part.index} of ${part.count}, ${own.length} of ${tests.length} tests and the set-up`);
  expected = own.length;
  const list = join(directory, "tests.txt");
  writeFileSync(list, [...[...all.keys()].filter(isSetup), ...own].join("\n"));
  return list;
}
console.log(`e2e: results in ${directory}`);
// The receiver of the webhooks has a private address.
const stack = await Stack.start({ ...app, env: { ...app.env, ALLOW_PRIVATE_NETWORK: "true" } });
let code: number;
const problems: string[] = [];
try {
  // The set-up runs in any case: the others depend on it. E2E_NO_SETUP=1 leaves it out.
  const filter = [...(only ? ["--grep", `${only}|sets the server up`] : []), ...(quick ? ["--grep-invert", "@slow"] : []), ...(process.env.E2E_NO_SETUP ? ["--no-deps"] : []), ...(part.count > 1 ? [`--test-list=${ownTests()}`] : [])];
  const receiver = await stack.neighbour(join(import.meta.dirname, "receiver.mjs"));
  code = await new Promise((resolve, reject) => {
    const child = spawn(playwright, ["test", ...filter], {
      cwd: import.meta.dirname,
      stdio: "inherit",
      // The stand-in has two pages of its own and none of the product.
      env: { ...process.env, ...(standin && { E2E_STANDIN: "1" }), E2E_URL: stack.url, E2E_RECEIVER: receiver, E2E_RESULTS: directory },
    });
    child.on("error", reject);
    child.on("close", (code) => resolve(code ?? 1));
  });
  // The shipped limits of ClickHouse are lower than what a query asks for.
  const lowered = (await stack.logs("app", 100_000)).split("\n").filter((line) => line.includes("lowered a setting of a query"));
  problems.push(...new Set(lowered.map((line) => line.replace(/^\S+\s+/, ""))));
  for (const service of SERVICES) writeFileSync(join(directory, `${service}.log`), await stack.logs(service, 2000));
} finally {
  await Stack.clean();
}
const ran = existsSync(join(directory, "times.json")) ? Object.keys(JSON.parse(readFileSync(join(directory, "times.json"), "utf8")) as object).length : 0;
if (ran < expected) problems.push(`only ${ran} of ${expected} tests of this part ran`);
// All that comes back from a VM is the output.
if (code !== 0) {
  for (const file of globSync(join(directory, "traces/*/error-context.md"))) {
    const text = readFileSync(file, "utf8");
    // The error is in the output already. Of the page, the menu says nothing.
    const start = Math.max(text.indexOf("- main"), 0);
    console.log(`\n${file}\n${text.slice(start, start + 4000).split("\n# Test source")[0]}`);
  }
  const log = readFileSync(join(directory, "app.log"), "utf8").replace(/\x1b\[[0-9;]*m/g, "");
  console.log(`\napp.log, warnings and errors:\n${log.split("\n").filter((line) => /\b(WARN|ERROR)\b|panicked/.test(line)).slice(0, 80).join("\n")}`);
}
const pictures = join(directory, "screenshots");
if (existsSync(pictures)) {
  const names = readdirSync(pictures).filter((name) => name.endsWith(".png")).sort();
  const items = names.map((name) => `<figure><figcaption>${name}</figcaption><img loading="lazy" src="screenshots/${name}"></figure>`);
  const style = "body{font:14px sans-serif;margin:2rem}figure{display:inline-block;margin:1rem;vertical-align:top}img{max-width:40rem;max-height:40rem;border:1px solid #999}";
  writeFileSync(join(directory, "screenshots.html"), `<!doctype html><meta charset="utf-8"><title>Screenshots</title><style>${style}</style>${items.join("")}`);
  console.log(`${names.length} screenshots: ${join(directory, "screenshots.html")}`);
}
if (code !== 0) problems.unshift("Playwright reported failures, see above");
finish("e2e", problems, directory);
