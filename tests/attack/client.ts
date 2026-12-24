// HTTP without the manners of `fetch`: bodies that are cut off or slow, headers of any size.
import http from "node:http";
import net from "node:net";

export interface Sent {
  method: string;
  path: string;
  headers?: Record<string, string | string[]>;
  body?: Buffer | string;
}

export interface Answer {
  /** 0: the connection ended without one. */
  status: number;
  ms: number;
  /** The start of it. */
  text: string;
  headers: http.IncomingHttpHeaders;
  /** Bytes that were on their way to the server, without the usual headers. */
  sent: number;
  error?: string;
}

export interface Place {
  host: string;
  port?: number;
  from?: () => string;
}

/** Of an answer. The rest is read and thrown away. */
const KEPT = 4_000_000;
/** More than the 60 s that the product gives SQL, or it is chance who gives up first. */
const PATIENCE = 90_000;

export class Client {
  private readonly port: number;
  /** For `raw` and `ignore`: where to, and from which of the addresses of this machine. */
  private readonly place: Place;
  private readonly agent: http.Agent;

  constructor(url: string, connections = 64, place: Place = { host: "127.0.0.1" }) {
    this.place = place;
    this.port = Number(new URL(url).port);
    this.agent = new http.Agent({ keepAlive: true, maxSockets: connections });
  }

  send({ method, path, headers = {}, body }: Sent): Promise<Answer> {
    const from = performance.now();
    const sent = (body?.length ?? 0) + path.length + JSON.stringify(headers).length;
    return new Promise((resolve) => {
      const end = (answer: Partial<Answer>) =>
        resolve({ status: 0, text: "", headers: {}, sent, ms: performance.now() - from, ...answer });
      const length = body === undefined ? {} : { "content-length": String(Buffer.byteLength(body)) };
      let request: http.ClientRequest;
      try {
        request = http.request({
          host: "127.0.0.1", port: this.port, method, path, agent: this.agent, headers: { ...length, ...headers },
        });
      } catch (error) {
        // Node refuses some addresses itself.
        return end({ error: String(error) });
      }
      request.setTimeout(PATIENCE, () => request.destroy(new Error(`no answer in ${PATIENCE / 1000} s`)));
      let isAnswered = false;
      request.on("response", (response) => {
        isAnswered = true;
        const parts: Buffer[] = [];
        let size = 0;
        const done = (error?: string) =>
          end({ status: response.statusCode ?? 0, headers: response.headers, text: Buffer.concat(parts).toString(), error });
        response.on("data", (part: Buffer) => {
          if (size < KEPT) parts.push(part);
          size += part.length;
        });
        response.on("end", () => done());
        response.on("error", (error) => done(String(error)));
        // Live events never end.
        if (String(response.headers["content-type"]).startsWith("text/event-stream")) {
          done();
          request.destroy();
        }
      });
      request.on("error", (error) => {
        // The server may answer before it has read all, and hang up.
        if (!isAnswered) end({ error: String(error) });
      });
      request.end(body);
    });
  }

  /** Bytes as they are. Ends with what came back until `ms` are over or the server hangs up. */
  raw(parts: (string | Buffer)[], pause: number, ms: number): Promise<string> {
    return new Promise((resolve) => {
      const socket = net.connect(this.to());
      let text = "";
      const end = () => {
        clearInterval(timer);
        clearTimeout(limit);
        socket.destroy();
        resolve(text);
      };
      const rest = [...parts];
      const next = () => {
        const part = rest.shift();
        if (part !== undefined) socket.write(part);
      };
      const timer = setInterval(next, pause);
      const limit = setTimeout(end, ms);
      socket.on("connect", next);
      socket.on("data", (part) => (text += part.toString("latin1").slice(0, 2000)));
      socket.on("close", end);
      socket.on("error", end);
    });
  }

  /** Asks, and takes nothing of the answer. */
  ignore(head: string, ms: number): Promise<void> {
    return new Promise((resolve) => {
      const socket = net.connect(this.to(), () => socket.write(head));
      socket.pause();
      const end = () => {
        clearTimeout(limit);
        socket.destroy();
        resolve();
      };
      const limit = setTimeout(end, ms);
      socket.on("close", end);
      socket.on("error", end);
    });
  }

  private to(): net.TcpNetConnectOpts {
    const { host, port, from } = this.place;
    return { host, port: port ?? this.port, localAddress: from?.() };
  }

  close() {
    this.agent.destroy();
  }
}
