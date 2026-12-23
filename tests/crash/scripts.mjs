// Scripts and their source maps from a slow server, next to the app: `/7.js` takes seven seconds, `/12.js` two.
import { createServer } from "node:http";

const MAP = JSON.stringify({ version: 3, sources: ["a.js"], sourcesContent: ["a()"], names: [], mappings: "AAAA" });
createServer((request, response) => {
  const number = Number(/^\/(\d+)\.js$/.exec(request.url ?? "")?.[1] ?? 0);
  const answer = request.url?.endsWith(".map") ? MAP : "a()\n//# sourceMappingURL=a.js.map";
  setTimeout(() => response.end(answer), (number % 10) * 1000);
}).listen(8000);
