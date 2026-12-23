// Live traffic of a large project: visitors who sign in, people who come back, new
// people. Every person is a random one of all, so few of them are in a cache.
import { randomUUID } from "node:crypto";
import type { Team } from "../../tools/test/lib/seed.ts";
import type { Sent } from "./missing.ts";

const BATCH = 100;

export class Traffic {
  sent = 0;
  refused = 0;
  /** Sent events that no deletion touches. */
  counted = 0;
  /** Each accepted event by its id. */
  accepted = new Map<string, Sent>();
  private stopped = false;
  private open = new Set<Promise<void>>();
  private running: Promise<void> = Promise.resolve();
  private url: string;
  private team: Team;
  private persons: number;
  private next = 0;

  constructor(url: string, team: Team, persons: number) {
    [this.url, this.team, this.persons] = [url, team, persons];
  }

  start(perSecond: number) {
    this.running = (async () => {
      const begin = performance.now();
      for (let batch = 0; !this.stopped; batch++) {
        const due = begin + (batch * BATCH * 1000) / perSecond;
        await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - performance.now())));
        const request = this.send().catch(() => void (this.refused += BATCH));
        this.open.add(request);
        void request.finally(() => this.open.delete(request));
      }
    })();
  }

  async stop() {
    this.stopped = true;
    await this.running;
    await Promise.all(this.open);
  }

  private async send() {
    const now = new Date().toISOString();
    const known = () => `user-${1 + Math.floor(Math.random() * this.persons)}`;
    const batch = Array.from({ length: BATCH }, (_, index) => {
      const event = (name: string, distinct_id: string, properties: Record<string, unknown> = {}) => ({
        uuid: randomUUID(), event: name, distinct_id, timestamp: now,
        properties: { $current_url: "https://shop.example.com/", $browser: "Chrome", $lib: "web", live: true, ...properties },
      });
      if (index < 20) return event("$pageview", randomUUID(), { $process_person_profile: false, counted: true });
      if (index < 32) return event("$identify", known(), { $anon_distinct_id: randomUUID(), $set: { last_login: now } });
      if (index < 40) {
        const user = `new-${this.team.id}-${this.next++}`;
        return event("$identify", user, { $anon_distinct_id: randomUUID(), $set: { email: `${user}@company.example`, plan: "free" } });
      }
      if (index < 60) return event("order placed", known(), { $set: { last_order: now } });
      return event("$pageview", known());
    });
    const response = await fetch(`${this.url}/batch/`, {
      method: "POST", headers: { "content-type": "application/json" },
      body: JSON.stringify({ api_key: this.team.token, batch, sent_at: now }), signal: AbortSignal.timeout(20_000),
    });
    await response.arrayBuffer();
    if (response.status === 200) {
      [this.sent, this.counted] = [this.sent + BATCH, this.counted + 20];
      for (const { uuid, distinct_id } of batch) this.accepted.set(uuid, { distinctId: distinct_id, at: Date.parse(now) });
    } else this.refused += BATCH;
  }
}
