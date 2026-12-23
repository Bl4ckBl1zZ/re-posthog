// The web server of whoever attacks, for cases/scripts.ts and cases/slow-maps.ts. It runs in a container next to the
// app, since a firewall can keep the app from reaching the machine itself. `/deep/3.js` is a script of that kind,
// `/asked` says which were read.
import { createServer } from "node:http";

const MAP = JSON.stringify({ version: 3, sources: ["a.js"], sourcesContent: ["a()"], names: [], mappings: "AAAA" });
const SCRIPTS = {
  good: () => "a()",
  // A few KB, deep enough for the stack of a thread.
  nested: () => `${"!".repeat(20_000)}a`,
  deep: () => "(".repeat(5_000_000),
  many: () => `${"if(a)b;else ".repeat(500_000)}c`,
  // Not deep, but its tree needs more memory than the container has.
  flat: () => "a(b,c);".repeat(2_500_000),
};
const texts = new Map(Object.entries(SCRIPTS).map(([name, make]) => [name, `${make()}\n//# sourceMappingURL=a.js.map`]));
const asked = new Set();
createServer((request, response) => {
  const path = request.url ?? "";
  if (path === "/asked") return void response.end(JSON.stringify([...asked]));
  if (path.endsWith(".map")) return void response.end(MAP);
  asked.add(path);
  // Never answers.
  if (path.startsWith("/slow/")) return;
  response.end(texts.get(path.split("/")[1]) ?? "");
}).listen(8000);
