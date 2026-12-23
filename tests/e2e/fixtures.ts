// What every browser test starts from. Import `test` and `expect` from here:
//
//   import { expect, test } from "../fixtures.ts";
//   test("shows the trend", async ({ page, data, shot }) => {
//     await data.capture([{ event: "signup", distinct_id: "ann" }]);
//     await page.goto("/insights");
//     await shot("trend");
//   });
//
// Each test has its own user, organisation and project, so tests can run together.
import { mkdirSync, readFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { test as base, expect, type Page } from "@playwright/test";
import { Api, type StoredEvent } from "../../tools/test/lib/api.ts";
import { seedAccounts, seedFlags, seedSession, type Accounts, type Flag, type Team } from "../../tools/test/lib/seed.ts";
import { sql } from "../../tools/test/lib/stack.ts";

/** The session cookie of the product. Its value is hashed into `sessions`. */
const COOKIE = process.env.SESSION_COOKIE ?? "session";

export interface NewEvent {
  event: string;
  distinct_id: string;
  properties?: Record<string, unknown>;
  /** Default: now. */
  timestamp?: Date;
}

/** As SDKs make it: a session counts for the time in its id. `n` tells those of one time apart. */
export function sessionId(start: Date | number, n = 0): string {
  const time = Number(start).toString(16).padStart(12, "0");
  return `${time.slice(0, 8)}-${time.slice(8)}-7000-8000-${String(n).padStart(12, "0")}`;
}

export class Data {
  readonly accounts: Accounts;
  readonly team: Team;
  readonly api: Api;

  constructor(url: string, accounts: Accounts) {
    this.accounts = accounts;
    this.team = accounts.teams[0];
    this.api = new Api(url, accounts);
  }

  /** Sends events like an SDK and returns when queries show all of them. */
  async capture(events: NewEvent[]): Promise<StoredEvent[]> {
    const uuids = new Set<string>();
    for (let start = 0; start < events.length; start += 500) {
      const batch = events.slice(start, start + 500).map(({ timestamp = new Date(), ...event }) => {
        const uuid = randomUUID();
        uuids.add(uuid);
        return { uuid, timestamp: timestamp.toISOString(), properties: {}, ...event };
      });
      const response = await fetch(`${this.api.url}/batch/`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ api_key: this.team.token, batch, sent_at: new Date().toISOString() }),
      });
      if (response.status !== 200) throw new Error(`/batch/ answered ${response.status}: ${await response.text()}`);
    }
    for (const end = Date.now() + 30_000; ; await new Promise((resolve) => setTimeout(resolve, 200))) {
      const stored = await this.api.events(this.team);
      const seen = new Set(stored.map((event) => event.uuid));
      if ([...uuids].every((uuid) => seen.has(uuid))) return stored;
      if (Date.now() > end) throw new Error(`only ${seen.size} of ${uuids.size} events are visible after 30 s`);
    }
  }

  /** Two weeks of a small shop: always the same, relative to today. */
  async shop(users = 40): Promise<StoredEvent[]> {
    const events: NewEvent[] = [];
    const today = new Date();
    today.setUTCHours(0, 0, 0, 0);
    const day = 86_400_000;
    for (let user = 0; user < users; user++) {
      const distinct_id = `shopper-${user}`;
      const browser = ["Chrome", "Firefox", "Safari"][user % 3];
      const set = { name: `Shopper ${user}`, plan: user % 4 ? "free" : "pro" };
      for (let visit = 0; visit < 1 + (user % 5); visit++) {
        const start = today.getTime() - ((user * 5 + visit * 3) % 14 + 1) * day + (user % 24) * 3_600_000;
        const at = (minutes: number) => new Date(start + minutes * 60_000);
        const common = { $browser: browser, $session_id: sessionId(at(0), user * 10 + visit) };
        events.push({ event: "$pageview", distinct_id, timestamp: at(0), properties: { ...common, $current_url: "https://shop.example.test/", $pathname: "/", $set: set } });
        if (user % 2 === 0) events.push({ event: "item added", distinct_id, timestamp: at(2), properties: { ...common, price: 5 + (user % 10) } });
        if (user % 4 === 0) events.push({ event: "order completed", distinct_id, timestamp: at(5), properties: { ...common, total: 5 + (user % 10) } });
      }
    }
    const stored = await this.capture(events);
    // The properties of persons are stored a moment after the events. A page that asks before
    // keeps an answer without them.
    const named = "SELECT uniq(distinct_id) FROM events WHERE person.properties.name IS NOT NULL";
    await expect.poll(async () => Number((await this.api.query(this.team, named))[0]?.[0]), { timeout: 30_000 }).toBe(users);
    return stored;
  }

  flags = (flags: Flag[]) => seedFlags({ sql }, this.team, flags);

  /** For anything else that a test needs to be there. */
  sql = sql;
}

interface Pictures {
  /** Saves pictures for review, at the width of a desktop and of a phone. Without `sizes` one, as the page is. */
  shot: (name: string, options?: { page?: Page; phone?: boolean; sizes?: boolean }) => Promise<void>;
}

interface Fixtures {
  /** `test.use({ signedIn: false })` for pages that visitors see. */
  signedIn: boolean;
  data: Data;
}

/** Containers that start on this computer change its network, and Chromium then gives up what it is
 * loading. That says nothing about the page: open it again. Every other error stays one. */
export function patient(page: Page): Page {
  const goto = page.goto.bind(page);
  page.goto = async (url, options) => {
    for (let attempt = 1; ; attempt++) {
      try {
        return await goto(url, options);
      } catch (error) {
        if (attempt === 4 || !String(error).includes("ERR_NETWORK_CHANGED")) throw error;
      }
    }
  };
  return page;
}

/** Without a user and without data, for pages that need no API. */
export const bare = base.extend<Pictures>({
  page: async ({ page }, use) => use(patient(page)),

  shot: async ({ page: own }, use, info) => {
    const directory = join(process.env.E2E_RESULTS ?? info.outputDir, "screenshots");
    mkdirSync(directory, { recursive: true });
    await use(async (name, { page = own, phone = true, sizes: isSized = true } = {}) => {
      if (!isSized) {
        await page.screenshot({ path: join(directory, `${name}.png`), animations: "disabled" });
        return;
      }
      const before = page.viewportSize();
      const sizes = { desktop: { width: 1440, height: 900 }, ...(phone && { phone: { width: 390, height: 844 } }) };
      for (const [size, viewport] of Object.entries(sizes)) {
        await page.setViewportSize(viewport);
        await page.evaluate(() => document.fonts.ready);
        const path = join(directory, `${name}-${size}.png`);
        await page.screenshot({ path, fullPage: true, animations: "disabled" });
        await info.attach(`${name}-${size}`, { body: readFileSync(path), contentType: "image/png" });
      }
      if (before) await page.setViewportSize(before);
    });
  },
});

export const test = bare.extend<Fixtures>({
  signedIn: [true, { option: true }],

  data: async ({ baseURL }, use) => {
    await use(new Data(baseURL ?? "", await seedAccounts({ sql }, ["Shop"])));
  },

  // Signs in without the form, which has a test of its own.
  context: async ({ context, signedIn, data, baseURL }, use) => {
    if (signedIn) {
      const value = await seedSession({ sql }, data.accounts.userId);
      await context.addCookies([{ name: COOKIE, value, url: baseURL ?? "", httpOnly: true, sameSite: "Lax" }]);
    }
    await use(context);
  },
});

export { expect };
