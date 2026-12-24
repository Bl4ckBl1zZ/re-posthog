// Three views of one SDK's events must agree: the calls of the application, what
// went over the wire, and what the product's query API shows.
import { setTimeout as sleep } from "node:timers/promises";
import { isDeepStrictEqual } from "node:util";
import type { Api, StoredEvent } from "../../tools/test/lib/api.ts";
import type { Team } from "../../tools/test/lib/seed.ts";
import type { Proxy, WireEvent } from "./proxy.ts";
import { expectedFlag, type Line } from "./scenario.ts";

/** Sent, but stored elsewhere or not at all: docs/compat/sdk/events.md. */
const MOVED = new Set(["$elements_chain", "$elements", "$process_person_profile", "$cookieless_mode", "$ignore_sent_at", "ph_product_tours", "$product_tours_activated", "$override_feature_flag_payloads"]);
/** Stored, although not sent. */
const ADDED = /^(\$ip|\$sent_at|\$geoip_.*|\$group_[0-4]|\$set|\$set_once|\$session_id|\$window_id|\$os)$/;
const PERSON = ["$set", "$set_once", "$unset"];

const show = (value: unknown) => JSON.stringify(value)?.slice(0, 120);

/** The server may add person properties that it takes from the event. */
function sameProperty(name: string, sent: unknown, stored: unknown): boolean {
  if (!PERSON.includes(name)) return isDeepStrictEqual(sent, stored);
  return Object.entries(sent ?? {}).every(([key, own]) => isDeepStrictEqual(own, (stored as Record<string, unknown>)?.[key]));
}

/** `late`: ms between the first and the accepted attempt. */
export function compareEvent(wire: WireEvent, stored: StoredEvent, late: number): string[] {
  const problems: string[] = [];
  if (wire.event !== stored.event) problems.push(`name ${show(wire.event)} became ${show(stored.event)}`);
  if (wire.distinct_id !== stored.distinct_id) problems.push(`distinct id ${show(wire.distinct_id)} became ${show(stored.distinct_id)}`);
  const personless = wire.properties.$process_person_profile === false;
  for (const [name, value] of Object.entries(wire.properties)) {
    if (MOVED.has(name) || (personless && PERSON.includes(name)) || name.startsWith("$group_")) continue;
    if (!sameProperty(name, value, stored.properties[name])) problems.push(`property ${name}: ${show(value)} became ${show(stored.properties[name])}`);
  }
  for (const name of Object.keys(stored.properties)) {
    if (!(name in wire.properties) && !ADDED.test(name)) problems.push(`property ${name} was added`);
  }
  const chain = wire.properties.$elements_chain;
  if (chain !== undefined && chain !== stored.elements_chain) problems.push("the elements chain changed");
  if (wire.timestamp) {
    // Client and server share a clock here, so the correction is only the way there.
    // Old SDKs repeat a request with the first sent_at, which moves the event by the
    // time in between. The server cannot see that.
    const apart = Math.abs(Date.parse(wire.timestamp) - Date.parse(`${stored.timestamp.replace(" ", "T")}Z`));
    if (!(apart < 3000 + late)) problems.push(`time ${wire.timestamp} became ${stored.timestamp}`);
  }
  return problems.map((problem) => `${wire.event} ${stored.uuid}: ${problem}`);
}

/** Looks until `count` events and all of `wanted` are there, at most `seconds`, then once more. */
export async function settledEvents(api: Api, team: Team, wanted: Set<string>, count: number, seconds = 20): Promise<StoredEvent[]> {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const stored = await api.events(team);
    const seen = new Set(stored.map((event) => event.uuid));
    const complete = seen.size >= count && [...wanted].every((uuid) => seen.has(uuid));
    if (complete || Date.now() > end) {
      // Duplicates and unwanted events can come later than the last one we want.
      await new Promise((resolve) => setTimeout(resolve, 1500));
      return api.events(team);
    }
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
}

export interface Subject {
  name: string;
  team: Team;
  proxy: Proxy;
  lines: Line[];
  /** Events that the SDK sends by itself. */
  automatic: string[];
}

/** Persons and groups are stored after their events, from a list in Postgres. Says so if it took a while. */
async function soon<T>(what: string, read: () => Promise<T>, isRight: (found: T) => boolean): Promise<T> {
  const begin = Date.now();
  for (;;) {
    const found = await read();
    const seconds = (Date.now() - begin) / 1000;
    if (isRight(found) || seconds > 15) {
      if (seconds > 1) console.log(`${what}: ${isRight(found) ? "there" : "still wrong"} ${seconds.toFixed(1)} s after the events`);
      return found;
    }
    await sleep(250);
  }
}

export async function compare(api: Api, subject: Subject): Promise<{ problems: string[]; events: number }> {
  const { team, proxy, lines, automatic } = subject;
  const problems: string[] = [];
  if (!lines.some((line) => "done" in line)) problems.push("the client program did not finish");

  // Rules of docs/architecture.md that every SDK depends on.
  for (const exchange of proxy.captures.filter((exchange) => !exchange.own)) {
    const fine = exchange.status === 200 || (exchange.status === 204 && exchange.beacon);
    if (!fine && !(exchange.status === 503 && exchange.retryAfter)) {
      problems.push(`${exchange.path} answered ${exchange.status}`);
    }
  }

  // Wire against store
  const wire = new Map<string, { event: WireEvent; first: number }>();
  const accepted = new Map<string, number>();
  for (const { events, at, accepted: taken } of proxy.captures) {
    for (const event of events) if (!wire.has(event.id)) wire.set(event.id, { event, first: at });
    for (const id of taken) if (!accepted.has(id)) accepted.set(id, at);
  }
  const wanted = new Set([...wire.values()].flatMap(({ event }) => (accepted.has(event.id) && event.uuid) || []));
  const stored = await settledEvents(api, team, wanted, accepted.size);
  const byUuid = Map.groupBy(stored, (event) => event.uuid);
  const unsent = new Set(stored);
  const nameless: { event: WireEvent; late: number }[] = [];
  for (const [id, { event, first }] of wire) {
    const label = `${event.event} ${event.uuid ?? "without a uuid"}`;
    const time = accepted.get(id);
    const late = (time ?? first) - first;
    if (time === undefined) problems.push(`${label} was never accepted, the SDK gave up`);
    if (!event.uuid) {
      if (time !== undefined) nameless.push({ event, late });
      continue;
    }
    const found = byUuid.get(event.uuid) ?? [];
    for (const one of found) unsent.delete(one);
    if (time !== undefined && found.length === 0) problems.push(`${label} was accepted but is missing`);
    if (found.length > 1) problems.push(`${label} is visible ${found.length} times`);
    if (found.length > 0) problems.push(...compareEvent(event, found[0], late));
  }
  // posthog-python 3 sends no uuids, so these are recognised by all they contain.
  for (const { event, late } of nameless) {
    const same = [...unsent].filter((one) => one.event === event.event && one.distinct_id === event.distinct_id);
    const match = same.find((one) => compareEvent(event, one, late).length === 0);
    if (match) unsent.delete(match);
    else if (same.length === 0) problems.push(`${event.event} of ${event.distinct_id} was accepted but is missing`);
    else problems.push(`${event.event} of ${event.distinct_id} was accepted but no stored event equals it, such as ${compareEvent(event, same[0], late)[0]}`);
  }
  for (const event of unsent) problems.push(`${event.event} ${event.uuid} is stored but was not sent`);

  // Calls against store
  const left = [...stored];
  for (const line of lines) {
    if (!("sent" in line)) continue;
    const { event, distinct_id, properties = {}, timestamp } = line.sent;
    const index = left.findIndex(
      (one) =>
        one.event === event && one.distinct_id === distinct_id &&
        Object.entries(properties).every(([name, value]) => sameProperty(name, value, one.properties[name])) &&
        (!timestamp || Math.abs(Date.parse(timestamp) - Date.parse(`${one.timestamp.replace(" ", "T")}Z`)) < 3000),
    );
    if (index < 0) problems.push(`the call ${event} ${distinct_id} ${show(properties)} has no event`);
    else left.splice(index, 1);
  }
  for (const event of left.filter((event) => !automatic.includes(event.event))) {
    problems.push(`${event.event} of ${event.distinct_id} was stored but nobody called for it`);
  }

  let flags = 0;
  for (const line of lines) {
    if ("forbidden" in line && stored.some((event) => event.event === line.forbidden)) {
      problems.push(`"${line.forbidden}" was stored although the user had opted out`);
    }
    if ("flag" in line) {
      flags++;
      const { how, key, user, plan, company, value, payload } = line.flag;
      const wanted = expectedFlag(key, user, plan, company);
      if (value !== wanted.value) problems.push(`flag ${key} (${how}) for ${user} is ${show(value)}, expected ${show(wanted.value)}`);
      if (payload !== undefined && !isDeepStrictEqual(payload, wanted.payload)) {
        problems.push(`payload of ${key} (${how}) for ${user} is ${show(payload)}, expected ${show(wanted.payload)}`);
      }
    }
    if ("unavailable" in line && line.unavailable !== null && line.unavailable !== false) {
      problems.push(`a flag without a server gave ${show(line.unavailable)}`);
    }
    if ("person" in line) {
      const { distinct_id, properties } = line.person;
      const names = Object.keys(properties);
      const columns = names.map((name) => `person.properties.${name}`).join(", ");
      const wanted = [names.map((name) => String(properties[name]))];
      const text = `SELECT DISTINCT ${columns} FROM events WHERE distinct_id = '${distinct_id}' LIMIT 10`;
      const rows = await soon(`person ${distinct_id}`, () => api.query(team, text), (rows) => isDeepStrictEqual(rows, wanted));
      if (!isDeepStrictEqual(rows, wanted)) problems.push(`person ${distinct_id} is ${show(rows)}, expected ${show(wanted)}`);
    }
    if ("same" in line) {
      const list = line.same.map((id) => `'${id}'`).join(", ");
      const rows = await api.query(team, `SELECT distinct_id, toString(person_id) FROM events WHERE distinct_id IN (${list}) LIMIT 1000`);
      const persons = new Set(rows.map((row) => row[1]));
      const ids = new Set(rows.map((row) => row[0]));
      if (persons.size !== 1 || ids.size !== line.same.length) {
        problems.push(`${line.same.join(" and ")} are ${persons.size} persons in ${ids.size} ids, expected one person`);
      }
    }
    if ("group" in line) {
      const { key, properties } = line.group;
      const text = `SELECT properties FROM groups WHERE index = 0 AND key = '${key}' LIMIT 10`;
      const read = async () => (await api.query(team, text)).map((row) => JSON.parse(String(row[0])));
      const got = await soon(`group ${key}`, read, (got) => isDeepStrictEqual(got, [properties]));
      if (!isDeepStrictEqual(got, [line.group.properties])) problems.push(`group ${line.group.key} is ${show(got)}`);
    }
  }
  if (flags === 0) problems.push("no flag was compared");

  // Recordings
  const sessions = new Map<string, number>();
  for (const exchange of proxy.exchanges) {
    for (const [session, count] of exchange.snapshots) sessions.set(session, (sessions.get(session) ?? 0) + count);
  }
  for (const [session, count] of sessions) {
    let items: Awaited<ReturnType<Api["recording"]>> = [];
    // Uploads wait up to 30 s for others, to share a file.
    for (const end = Date.now() + 50_000; Date.now() < end && items.length < count; await new Promise((r) => setTimeout(r, 300))) {
      items = await api.recording(team, session);
    }
    if (items.length !== count) problems.push(`recording ${session} has ${items.length} items, ${count} were accepted`);
    if (!items.some((item) => item.type === 2)) problems.push(`recording ${session} has no full snapshot`);
  }
  if (subject.name.startsWith("browser") && sessions.size === 0) problems.push("nothing was recorded");
  return { problems, events: stored.length };
}
