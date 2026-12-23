// Stands between one SDK and the server. Records what the SDK sent and what the
// server answered, and can answer 503 in its place.
import { createServer, request as forward, type IncomingMessage, type ServerResponse } from "node:http";
import { brotliDecompressSync, gunzipSync, inflateSync, zstdDecompressSync } from "node:zlib";
import { setTimeout as sleep } from "node:timers/promises";

export interface WireEvent {
  /** The uuid, or the whole content where an SDK sends none. */
  id: string;
  uuid?: string;
  event: string;
  distinct_id: string;
  properties: Record<string, unknown>;
  timestamp?: string;
}

export interface Exchange {
  at: number;
  method: string;
  path: string;
  status: number;
  /** Refused by this proxy and not by the server. */
  own: boolean;
  retryAfter: boolean;
  events: WireEvent[];
  /** Spans, in base64 as they came. */
  spans?: string;
  /** A beacon, whose answer nobody reads, may get 204. */
  beacon: boolean;
  /** Ids of the events that the server took. */
  accepted: string[];
  /** Number of rrweb events, by session. */
  snapshots: Map<string, number>;
}

const CAPTURE = /^\/(e|i\/v0\/e|batch|capture|track|engage|i\/v1\/analytics\/events|i\/v1\/ai\/events|i\/v0\/ai\/(?:otel|batch))\/?$/;
const REPLAY = /^\/s\/?$/;
const FLAGS = /^\/(flags|decide)\/?$/;

type Json = Record<string, any>;

export function unpack(body: Buffer): Json | Json[] {
  let data = body;
  for (let round = 0; round < 3; round++) {
    if (data[0] === 0x1f && data[1] === 0x8b) {
      data = gunzipSync(data);
      continue;
    }
    const text = data.toString();
    if (text.startsWith("data=")) data = Buffer.from(decodeURIComponent(text.slice(5).split("&")[0]), "base64");
    else if (/^[A-Za-z0-9+/]+=*$/.test(text.slice(0, 128))) data = Buffer.from(text, "base64");
    else break;
  }
  return JSON.parse(data.toString());
}

/** The events as they must be stored, in one shape for all protocols. */
function wireEvents(path: string, body: Buffer): WireEvent[] {
  const root = unpack(body);
  const list: Json[] = Array.isArray(root) ? root : (root.batch ?? [root]);
  return list.map((event) => {
    const properties = { ...event.properties };
    // The root wins over the same key inside the properties.
    for (const name of ["$set", "$set_once"]) {
      if (event[name]) properties[name] = { ...properties[name], ...event[name] };
    }
    if (path.startsWith("/i/v1/")) {
      if (event.session_id) properties.$session_id = event.session_id;
      if (event.window_id) properties.$window_id = event.window_id;
      if (event.options?.process_person_profile !== undefined) properties.$process_person_profile = event.options.process_person_profile;
    }
    const distinct_id = String(event.distinct_id ?? event.$distinct_id ?? properties.distinct_id);
    const content = { event: event.event, distinct_id, properties, timestamp: event.timestamp };
    return { id: event.uuid ?? JSON.stringify(content), uuid: event.uuid, ...content };
  });
}

/** The text of an answer, which the server may compress for the SDK. */
function plain(encoding: string | string[] | undefined, body: Buffer): string {
  const decoders: Record<string, (data: Buffer) => Buffer> = {
    gzip: gunzipSync, br: brotliDecompressSync, zstd: zstdDecompressSync, deflate: inflateSync,
  };
  const decode = decoders[String(encoding)];
  return (decode ? decode(body) : body).toString();
}

const read = async (stream: IncomingMessage) => {
  const parts: Buffer[] = [];
  for await (const part of stream) parts.push(part);
  return Buffer.concat(parts);
};

export class Proxy {
  readonly url: string;
  readonly exchanges: Exchange[] = [];
  private target: URL;
  /** Paths that this test answers itself: old scripts that the product does not have. */
  files: Record<string, Buffer> = {};
  private refuse = 0;
  private refuseFlags = false;
  private server;

  constructor(port: number, target: string) {
    this.url = `http://127.0.0.1:${port}`;
    this.target = new URL(target);
    this.server = createServer((request, response) => {
      this.handle(request, response).catch((error) => {
        console.error(`proxy: ${error}`);
        response.destroy();
      });
    });
    this.server.listen(port, "127.0.0.1");
  }

  close() {
    this.server.closeAllConnections();
    this.server.close();
  }

  get captures() {
    return this.exchanges.filter((exchange) => CAPTURE.test(exchange.path) && exchange.method === "POST");
  }

  refuseNext(count: number) {
    this.refuse = count;
  }

  /** Every event that was refused has been accepted since. */
  async untilAccepted(seconds = 40): Promise<boolean> {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(100)) {
      const accepted = new Set(this.captures.flatMap((exchange) => exchange.accepted));
      const refused = this.captures.filter((exchange) => exchange.accepted.length === 0).flatMap((exchange) => exchange.events);
      if (this.refuse === 0 && refused.every((event) => accepted.has(event.id))) return true;
    }
    return false;
  }

  private async handle(request: IncomingMessage, response: ServerResponse) {
    const url = new URL(request.url ?? "/", this.url);
    const path = url.pathname;
    const body = await read(request);
    if (path.startsWith("/__control/")) {
      if (path.endsWith("/refuse")) this.refuse = Number(url.searchParams.get("count"));
      if (path.endsWith("/refuse-flags")) this.refuseFlags = url.searchParams.get("on") === "1";
      if (path.endsWith("/wait-until-accepted")) await this.untilAccepted();
      response.end();
      return;
    }
    const file = this.files[path];
    if (file) {
      response.writeHead(200, { "content-type": "application/javascript", "access-control-allow-origin": "*" });
      response.end(file);
      return;
    }
    const posted = request.method === "POST";
    const capture = posted && CAPTURE.test(path);
    const own = (capture && this.refuse > 0) || (posted && this.refuseFlags && FLAGS.test(path));
    const answer = own ? this.refusal(request) : await this.pass(request, body);
    if (own && capture) this.refuse--;
    // Recorded before the SDK can react to the answer.
    const spans = path.startsWith("/i/v0/ai/otel");
    const events = capture && !spans ? wireEvents(path, body) : [];
    const beacon = url.searchParams.get("beacon") === "1";
    let accepted: string[] = [];
    if (answer.status === 200 && path.startsWith("/i/v1/")) {
      const { results = {} } = JSON.parse(plain(answer.headers["content-encoding"], answer.body) || "{}") as { results?: Record<string, { result: string }> };
      accepted = Object.keys(results).filter((uuid) => ["ok", "warning"].includes(results[uuid].result));
    } else if (answer.status === 200 || (answer.status === 204 && beacon)) {
      accepted = events.map((event) => event.id);
    }
    const snapshots = new Map<string, number>();
    if (posted && REPLAY.test(path) && (answer.status === 200 || (answer.status === 204 && beacon))) {
      for (const event of [unpack(body)].flat()) {
        const { $session_id: session, $snapshot_data: data } = event.properties;
        snapshots.set(session, (snapshots.get(session) ?? 0) + [data].flat().length);
      }
    }
    this.exchanges.push({
      at: Date.now(), method: request.method ?? "", path, status: answer.status, own, beacon, events, accepted, snapshots,
      ...(spans && { spans: body.toString("base64") }),
      retryAfter: answer.headers["retry-after"] !== undefined,
    });
    response.writeHead(answer.status, answer.headers);
    response.end(answer.body);
  }

  private refusal(request: IncomingMessage) {
    // What the product answers when its log is full, but with a short wait.
    const headers: Record<string, string> = {
      "retry-after": "1",
      "access-control-allow-origin": request.headers.origin ?? "*",
      "access-control-allow-credentials": "true",
      "access-control-expose-headers": "retry-after",
    };
    return { status: 503, headers, body: Buffer.from("transient error, please retry") };
  }

  private pass(request: IncomingMessage, body: Buffer): Promise<{ status: number; headers: Json; body: Buffer }> {
    return new Promise((resolve, reject) => {
      // The answers are read here, so they come as they are.
      const headers = { ...request.headers, host: this.target.host, "content-length": String(body.length), "accept-encoding": "identity" };
      delete (headers as Json)["transfer-encoding"];
      const outgoing = forward(
        { host: this.target.hostname, port: this.target.port, method: request.method, path: request.url, headers },
        async (incoming) => {
          const answer = await read(incoming);
          const { connection, "transfer-encoding": _, "keep-alive": __, ...kept } = incoming.headers;
          resolve({ status: incoming.statusCode ?? 502, headers: { ...kept, "content-length": answer.length }, body: answer });
        },
      );
      outgoing.on("error", reject);
      outgoing.end(body);
    });
  }
}
