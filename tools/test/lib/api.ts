// What the tests need from the product's own API. Paths are here and in
// tests/load/loadcheck.rs, nowhere else.
import type { Accounts, Team } from "./seed.ts";

export interface StoredEvent {
  uuid: string;
  event: string;
  distinct_id: string;
  properties: Record<string, unknown>;
  timestamp: string;
  elements_chain: string;
  person_id: string;
}

export class Api {
  url: string;
  accounts: Accounts;

  constructor(url: string, accounts: Accounts) {
    this.url = url;
    this.accounts = accounts;
  }

  private async call(path: string, body?: unknown): Promise<Response> {
    const response = await fetch(this.url + path, {
      method: body ? "POST" : "GET",
      headers: { authorization: `Bearer ${this.accounts.apiKey}`, "content-type": "application/json" },
      body: body ? JSON.stringify(body) : undefined,
      signal: AbortSignal.timeout(60_000),
    });
    if (!response.ok && response.status !== 404) {
      throw new Error(`${path} answered ${response.status}: ${(await response.text()).slice(0, 300)}`);
    }
    return response;
  }

  async query(team: Team, hogql: string): Promise<unknown[][]> {
    const path = `/api/environments/${team.id}/query/`;
    const response = await this.call(path, {
      query: { kind: "HogQLQuery", query: hogql },
      refresh: "force_blocking",
    });
    if (response.status === 404) throw new Error(`the server has no ${path}`);
    const { results } = (await response.json()) as { results: unknown[][] };
    return results;
  }

  /** The answer to a query of any kind. */
  async run(team: Team, query: object): Promise<{ results: any[] }> {
    const response = await this.call(`/api/environments/${team.id}/query/`, { query, refresh: "force_blocking" });
    return (await response.json()) as { results: any[] };
  }

  /** Every stored event of the team. */
  async events(team: Team): Promise<StoredEvent[]> {
    const rows = await this.query(
      team,
      "SELECT toString(uuid), event, distinct_id, properties, toString(timestamp), elements_chain, " +
        "toString(person_id) FROM events ORDER BY timestamp, uuid LIMIT 50000",
    );
    return rows.map((row) => {
      const [uuid, event, distinct_id, properties, timestamp, elements_chain, person_id] = row as string[];
      return { uuid, event, distinct_id, properties: JSON.parse(properties), timestamp, elements_chain, person_id };
    });
  }

  /** The rrweb events of a recording, or none. */
  async recording(team: Team, session: string): Promise<{ type: number; data: unknown; timestamp: number }[]> {
    const response = await this.call(`/api/projects/${team.id}/session_recordings/${session}/snapshots`);
    if (response.status === 404) return [];
    // A window and an event on each line.
    const lines = (await response.text()).split("\n").filter(Boolean);
    return lines.map((line) => JSON.parse(line)[1]);
  }
}
