// A customer's server for webhooks. It runs in a container in the network of the app, since
// a firewall can keep the app from reaching the machine itself.
// The first part of a path says which test it is for, and a GET on it gives what came there.
import { createServer } from "node:http";

const received = new Map();
createServer(async (request, response) => {
  const [, test, ...path] = (request.url ?? "").split("/");
  const all = received.get(test) ?? [];
  if (request.method === "GET") return response.end(JSON.stringify(all));
  const parts = [];
  for await (const part of request) parts.push(part);
  all.push({ path: `/${path.join("/")}`, headers: request.headers, body: Buffer.concat(parts).toString() });
  received.set(test, all);
  response.end("ok");
}).listen(8000);
