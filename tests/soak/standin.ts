// The other side: a webhook, a chat service and the target of an alert. Runs in a container
// next to the app, since a machine can have a firewall between its containers and itself.
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";

/** A share of things, but always the same ones. */
const share = (id: string, percent: number) => parseInt(id.replaceAll("-", "").slice(-6), 16) % 100 < percent;

/** What came, as JSON. */
export interface Received {
  /** The ids of the requests to the webhook, by the uuid of the event. */
  hook: Record<string, string[]>;
  repeated: number;
  chat: Record<string, number>;
  /** The ids of the messages about issues, by path. */
  issues: Record<"/errors" | "/reopened" | "/spiking", string[]>;
  alerts: number;
  unexpected: string[];
}

class Receiver {
  /** How often each event came to the webhook, by its uuid. */
  readonly hook = new Map<string, Set<string>>();
  /** Requests to the webhook that had come before. */
  repeated = 0;
  readonly chat = new Map<string, number>();
  readonly issues = { "/errors": new Set<string>(), "/reopened": new Set<string>(), "/spiking": new Set<string>() };
  alerts = 0;
  readonly unexpected: string[] = [];
  private refused = new Set<string>();
  private server: Server;

  constructor() {
    this.server = createServer((request, response) => {
      this.answer(request, response).catch((error) => {
        this.unexpected.push(String(error));
        response.writeHead(500).end();
      });
    });
  }

  listen(port: number) {
    this.server.listen(port, "0.0.0.0");
  }

  private received = (): Received => ({
    hook: Object.fromEntries([...this.hook].map(([uuid, ids]) => [uuid, [...ids]])),
    repeated: this.repeated,
    chat: Object.fromEntries(this.chat),
    issues: {
      "/errors": [...this.issues["/errors"]],
      "/reopened": [...this.issues["/reopened"]],
      "/spiking": [...this.issues["/spiking"]],
    },
    alerts: this.alerts,
    unexpected: this.unexpected,
  });

  private async answer(request: IncomingMessage, response: ServerResponse) {
    if (request.method === "GET" && request.url === "/received") {
      return void response.writeHead(200).end(JSON.stringify(this.received()));
    }
    let body = "";
    for await (const part of request) body += part;
    const { uuid = "", text = "" } = JSON.parse(body) as { uuid?: string; text?: string };
    /** Some events are refused the first time. */
    const refuses = (id: string, percent: number) => {
      if (!share(id, percent) || this.refused.has(id)) return false;
      this.refused.add(id);
      return true;
    };
    switch (request.url) {
      case "/hook": {
        const id = String(request.headers["webhook-id"] ?? "");
        if (refuses(uuid, 5)) return void response.writeHead(503).end("busy");
        const ids = this.hook.get(uuid) ?? new Set();
        this.hook.set(uuid, ids);
        if (ids.has(id)) this.repeated++;
        ids.add(id);
        if (share(uuid, 50)) await new Promise((done) => setTimeout(done, 200));
        return void response.writeHead(200).end("ok");
      }
      case "/chat":
        if (refuses(text, 5)) return void response.writeHead(429, { "retry-after": "2" }).end("slow down");
        this.chat.set(text, (this.chat.get(text) ?? 0) + 1);
        return void response.writeHead(200).end("ok");
      case "/errors":
      case "/reopened":
      case "/spiking":
        this.issues[request.url].add(uuid);
        return void response.writeHead(200).end("ok");
      case "/alert":
        this.alerts++;
        return void response.writeHead(200).end("ok");
      default:
        this.unexpected.push(`${request.method} ${request.url}`);
        response.writeHead(404).end();
    }
  }
}

if (import.meta.main) new Receiver().listen(8080);
