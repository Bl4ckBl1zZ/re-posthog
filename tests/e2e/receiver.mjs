// A customer's server for webhooks. It runs in a container in the network of the app, since
// a firewall can keep the app from reaching the machine itself.
// The first part of a path says which test it is for, and a GET on it gives what came there.
// If it starts with `s3-`, it is a store like S3, and the GET gives its files, in base64.
import { createServer } from "node:http";

const received = new Map();

/** The access key that the stores take. */
const KEY = "synthetic-key";
const stores = new Map();

function store(test, request, url, body) {
  if (!stores.has(test)) stores.set(test, { files: new Map(), uploads: new Map() });
  const { files, uploads } = stores.get(test);
  const path = decodeURIComponent(url.pathname).slice(`/${test}`.length);
  if (request.method === "GET") return [200, JSON.stringify(Object.fromEntries([...files].map(([name, file]) => [name, file.toString("base64")])))];
  if (!request.headers.authorization?.includes(`Credential=${KEY}/`)) return [403, "<Error><Code>InvalidAccessKeyId</Code></Error>"];
  const parts = uploads.get(url.searchParams.get("uploadId"));
  if (request.method === "POST" && url.searchParams.has("uploads")) {
    const id = `upload-${uploads.size}`;
    uploads.set(id, new Map());
    return [200, `<InitiateMultipartUploadResult><UploadId>${id}</UploadId></InitiateMultipartUploadResult>`];
  }
  if (request.method === "POST" && parts) {
    // A file is there when its upload is complete, and not before.
    files.set(path, Buffer.concat([...parts].sort(([a], [b]) => a - b).map(([, part]) => part)));
    return [200, "<CompleteMultipartUploadResult><ETag>e</ETag></CompleteMultipartUploadResult>"];
  }
  if (request.method === "POST" && url.searchParams.has("delete")) {
    const keys = [...body.toString().matchAll(/<Key>([^<]*)<\/Key>/g)].map(([, key]) => key);
    for (const key of keys) files.delete(`${path.replace(/\/$/, "")}/${key}`);
    return [200, `<DeleteResult>${keys.map((key) => `<Deleted><Key>${key}</Key></Deleted>`).join("")}</DeleteResult>`];
  }
  if (request.method === "PUT") {
    if (parts) parts.set(Number(url.searchParams.get("partNumber")), body);
    else files.set(path, body);
    return [200, ""];
  }
  if (request.method === "DELETE") {
    if (!parts) files.delete(path);
    return [204, ""];
  }
  console.log(`the store does not know ${request.method} ${request.url}`);
  return [400, "<Error><Code>InvalidRequest</Code></Error>"];
}

createServer(async (request, response) => {
  const [, test, ...path] = (request.url ?? "").split("/");
  const parts = [];
  for await (const part of request) parts.push(part);
  if (test.startsWith("s3-")) {
    const [status, answer] = store(test, request, new URL(request.url, "http://store"), Buffer.concat(parts));
    return response.writeHead(status, { etag: '"e"' }).end(answer);
  }
  const all = received.get(test) ?? [];
  if (request.method === "GET") return response.end(JSON.stringify(all));
  all.push({ path: `/${path.join("/")}`, headers: request.headers, body: Buffer.concat(parts).toString() });
  received.set(test, all);
  response.end("ok");
}).listen(8000);
