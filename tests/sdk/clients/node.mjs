// Calls posthog-node like an application does and reports every call.
// Arguments: package name, and settings as JSON.
import { writeSync } from "node:fs";

const [, , name, text] = process.argv;
const settings = JSON.parse(text);
const { PostHog } = await import(name);
const old = name === "posthog-node-4";
const say = (line) => writeSync(1, JSON.stringify(line) + "\n");
const control = (path) => fetch(`${settings.host}/__control/${path}`, { method: "POST" });

const client = new PostHog(settings.token, { host: settings.host, flushInterval: 500 });
client.on?.("error", () => {});
const capture = (event, distinctId, properties = {}, more = {}) => {
  client.capture({ distinctId, event, properties, ...more });
  say({ sent: { event, distinct_id: distinctId, properties, timestamp: more.timestamp?.toISOString() } });
};

// Capture
capture("single event", "user-1", {
  text: "Grüße 😀 \" \\ \n", number: 12.5, big: 9007199254740991, no: false, none: null, list: [1, "two", { three: 3 }],
  nested: { a: { b: { c: "d" } } },
});
capture("event with a time", "user-1", {}, { timestamp: new Date(Date.now() - 86_400_000 * 3) });
await client.flush();

// Batches of 100 and a rest
for (let index = 0; index < 250; index++) capture("batch event", `batch-user-${index % 7}`, { index });
await client.flush();

// Persons
client.identify({ distinctId: "user-2", properties: { $set: { plan: "pro", city: "Berlin" }, $set_once: { first: "one" } } });
say({ sent: { event: "$identify", distinct_id: "user-2" } });
capture("with properties", "user-2", { $set: { city: "Paris" }, $set_once: { first: "two" } });
say({ person: { distinct_id: "user-2", properties: { plan: "pro", city: "Paris", first: "one" } } });
capture("before alias", "user-3-old");
await client.flush();
client.alias({ distinctId: "user-3", alias: "user-3-old" });
say({ sent: { event: "$create_alias", distinct_id: "user-3", properties: { alias: "user-3-old" } } });
capture("after alias", "user-3");
say({ same: ["user-3", "user-3-old"] });
await client.flush();

// Groups
client.groupIdentify({ groupType: "company", groupKey: "acme", properties: { size: 5, name: "Acme" }, distinctId: "user-1" });
say({ sent: { event: "$groupidentify", distinct_id: "user-1", properties: { $group_type: "company", $group_key: "acme" } } });
say({ group: { key: "acme", properties: { size: 5, name: "Acme" } } });
capture("in a group", "user-1", {}, { groups: { company: "acme" } });
await client.flush();

// Flags, from the server and with local evaluation
async function flags(client, how, options) {
  for (let index = 0; index < 12; index++) {
    const user = `flag-user-${index}`;
    const plan = index % 2 ? "pro" : "free";
    const company = `company-${index}`;
    const about = { ...options, personProperties: { plan }, groups: { company } };
    const all = await client.getAllFlags(user, about);
    for (const key of ["half", "variant", "pro-only", "company-half", "switched-off"]) {
      say({ flag: { how, key, user, plan, company, value: all[key] ?? false } });
    }
    const value = await client.getFeatureFlag("variant", user, about);
    const payload = await client.getFeatureFlagPayload("variant", user, value, about);
    say({ flag: { how, key: "variant", user, plan, company, value, payload: payload ?? null } });
  }
}
await flags(client, "server", {});
const local = new PostHog(settings.token, {
  host: settings.host, flushInterval: 500, featureFlagsPollingInterval: 30_000,
  ...(old ? { personalApiKey: settings.personalKey } : { secretKey: settings.secretKey }),
});
await local.reloadFeatureFlags();
await flags(local, "local", { onlyEvaluateLocally: true });
await local.shutdown();

// The server refuses twice, then works again. Nothing may be lost.
await control("refuse?count=2");
for (let index = 0; index < 3; index++) capture("during outage", "user-1", { index });
await client.flush().catch(() => {});
await control("wait-until-accepted");
capture("after outage", "user-1");
await control("refuse-flags?on=1");
say({ unavailable: (await client.getFeatureFlag("half", "flag-user-outage").catch((error) => `threw ${error}`)) ?? null });
await control("refuse-flags?on=0");

// Opt out
await client.disable();
client.capture({ distinctId: "user-1", event: "while opted out" });
say({ forbidden: "while opted out" });
// capture() checks this only when it adds the event to the queue, a little later.
await client.flush();
await new Promise((resolve) => setTimeout(resolve, 200));
await client.enable();
capture("after opting in", "user-1");

// What is still queued must go out when the application ends.
for (let index = 0; index < 5; index++) capture("at exit", "user-1", { index });
await client.shutdown();
say({ done: true });
