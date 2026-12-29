// posthog-js in Chromium: from the npm package and through the script-tag loader.
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import type { Browser } from "playwright-core";
import type { Team } from "../../tools/test/lib/seed.ts";
import type { Proxy } from "./proxy.ts";
import type { Line } from "./scenario.ts";

const packages = new URL("./node_modules/", import.meta.url);
const NAMES = { "1.467.13": "posthog-js", "1.150.0": "posthog-js-1150" } as const;
export type Version = keyof typeof NAMES;
const file = (version: Version, name: string) => readFileSync(new URL(`${NAMES[version]}/dist/${name}`, packages));

/** The loader that PostHog tells users to paste, shortened to what the tests call:
 * it queues calls until array.js has replaced the queue. */
const LOADER = `!function(t,e){var o,n,p,r;e.__SV||(window.posthog=e,e._i=[],e.init=function(i,s,a){
function g(t,e){var o=e.split(".");2==o.length&&(t=t[o[0]],e=o[1]),t[e]=function(){t.push([e].concat(Array.prototype.slice.call(arguments,0)))}}
(p=t.createElement("script")).type="text/javascript",p.crossOrigin="anonymous",p.async=!0,
p.src=s.api_host.replace(".i.posthog.com","-assets.i.posthog.com")+"/static/array.js",
(r=t.getElementsByTagName("script")[0]).parentNode.insertBefore(p,r);var u=e;
for(void 0!==a?u=e[a]=[]:a="posthog",u.people=u.people||[],u.toString=function(t){var e="posthog";return"posthog"!==a&&(e+="."+a),t||(e+=" (stub)"),e},
u.people.toString=function(){return u.toString(1)+".people (stub)"},
o="capture identify alias group register unregister setPersonProperties onFeatureFlags getFeatureFlag opt_in_capturing opt_out_capturing get_distinct_id get_session_id".split(" "),n=0;n<o.length;n++)g(u,o[n]);
e._i.push([i,s,a])},e.__SV=1)}(document,window.posthog||[]);`;

/** Serves pages from another origin than the API, as in real use. */
export function pages(port: number) {
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? "/", "http://x");
    if (url.pathname.startsWith("/npm/")) {
      response.writeHead(200, { "content-type": "application/javascript" });
      response.end(file(url.pathname.split("/")[2] as Version, "module.js"));
      return;
    }
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    if (url.pathname === "/left") {
      response.end("<!doctype html><title>Left</title><h1>Another site</h1>");
      return;
    }
    const { version, how, token, host } = Object.fromEntries(url.searchParams);
    // Without the filter, headless browsers count as bots and nothing is sent.
    const config = JSON.stringify({ api_host: host, opt_out_useragent_filter: true, person_profiles: "identified_only", capture_pageleave: false });
    const start = `posthog.init(${JSON.stringify(token)}, {...${config}, loaded: () => { window.loaded = true }});`;
    const script = how === "npm"
      ? `<script type="module">import posthog from "/npm/${version}/module.js"; window.posthog = posthog; ${start}</script>`
      : `<script>${LOADER}\n${start}posthog.capture("before load", {queued: true});</script>`;
    response.end(`<!doctype html><html><head><title>Shop</title>${script}</head>
      <body><h1>Shop</h1><button id="buy" class="primary">Buy now</button><ul id="list"></ul></body></html>`);
  });
  server.listen(port, "127.0.0.1");
  return { url: `http://127.0.0.1:${port}`, close: () => (server.closeAllConnections(), server.close()) };
}

export async function browserClient(
  browser: Browser, site: string, version: Version, how: "npm" | "loader", team: Team, proxy: Proxy,
): Promise<Line[]> {
  const lines: Line[] = [];
  // The product serves one version of the script. A user who wants an old one hosts it.
  if (how === "loader" && version === "1.150.0") proxy.files["/static/array.js"] = file(version, "array.js");
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  page.on("pageerror", (error) => console.error(`${version} ${how}: ${error}`));
  const query = new URLSearchParams({ version, how, token: team.token, host: proxy.url });
  try {
    await page.goto(`${site}/shop?${query}`);
    await page.waitForFunction("window.loaded === true");
    const anonymous = (await page.evaluate("posthog.get_distinct_id()")) as string;
    let user = anonymous;
    const capture = async (event: string, properties: Record<string, unknown> = {}) => {
      await page.evaluate(([event, properties]) => (window as any).posthog.capture(event, properties), [event, properties] as const);
      lines.push({ sent: { event, distinct_id: user, properties } });
    };
    lines.push({ sent: { event: "$pageview", distinct_id: user } });
    if (how === "loader") lines.push({ sent: { event: "before load", distinct_id: user, properties: { queued: true } } });

    await capture("single event", { text: "Grüße 😀 \" \\ \n", number: 12.5, no: false, list: [1, "two", { three: 3 }], nested: { a: { b: "c" } } });
    for (let index = 0; index < 20; index++) await capture("batch event", { index });
    await page.click("#buy");
    lines.push({ sent: { event: "$autocapture", distinct_id: user, properties: { $event_type: "click" } } });

    const flag = async (key: string, plan?: string) => {
      const [value, payload] = (await page.evaluate(
        (key) => [(window as any).posthog.getFeatureFlag(key), (window as any).posthog.getFeatureFlagPayload(key) ?? null], key,
      )) as [unknown, unknown];
      lines.push({ flag: { how: "browser", key, user, plan, value: value ?? false, payload } });
    };
    const flagsLoaded = () => page.evaluate(
      () => new Promise<void>((resolve) => {
        const posthog = (window as any).posthog;
        // Called at once if flags are there already, so ask for new ones first.
        let asked = false;
        posthog.onFeatureFlags(() => asked && resolve());
        asked = true;
        posthog.reloadFeatureFlags();
      }),
    );
    await flagsLoaded();
    for (const key of ["half", "variant", "pro-only", "switched-off"]) await flag(key);

    // From anonymous to known: both must be one person.
    user = `browser-user-${version}-${how}`;
    await page.evaluate((user) => (window as any).posthog.identify(user, { plan: "pro", city: "Berlin" }, { first: "one" }), user);
    lines.push({ sent: { event: "$identify", distinct_id: user, properties: { $anon_distinct_id: anonymous } } });
    lines.push({ same: [anonymous, user] });
    await flagsLoaded();
    for (const key of ["half", "variant", "pro-only"]) await flag(key, "pro");
    await page.evaluate(() => (window as any).posthog.setPersonProperties({ city: "Paris" }, { first: "two" }));
    lines.push({ sent: { event: "$set", distinct_id: user } });
    lines.push({ person: { distinct_id: user, properties: { plan: "pro", city: "Paris", first: "one" } } });
    await page.evaluate((user) => (window as any).posthog.alias(`${user}-alias`, user), user);
    lines.push({ sent: { event: "$create_alias", distinct_id: user, properties: { alias: `${user}-alias` } } });
    await page.evaluate(() => (window as any).posthog.group("company", "acme", { size: 5, name: "Acme" }));
    lines.push({ sent: { event: "$groupidentify", distinct_id: user, properties: { $group_type: "company", $group_key: "acme" } } });
    lines.push({ group: { key: "acme", properties: { size: 5, name: "Acme" } } });
    await capture("in a group");
    await page.evaluate(() => (window as any).posthog.register({ campaign: "winter" }));
    await capture("with a super property");

    // The server refuses once. The browser tries again after 3 to 6 seconds.
    await page.waitForTimeout(3500);
    proxy.refuseNext(1);
    for (let index = 0; index < 3; index++) await capture("during outage", { index });
    if (!(await proxy.untilAccepted())) lines.push({ unavailable: "events of the outage were not sent again" });
    await capture("after outage");

    // Something to record
    await page.evaluate(() => {
      for (const text of ["one", "two", "three"]) {
        const item = document.createElement("li");
        item.textContent = text;
        document.getElementById("list")?.append(item);
      }
    });
    await page.mouse.move(200, 200, { steps: 5 });
    for (let wait = 0; wait < 150 && !proxy.exchanges.some((exchange) => exchange.snapshots.size > 0); wait++) {
      await page.waitForTimeout(100);
    }

    await page.evaluate(() => {
      const posthog = (window as any).posthog;
      posthog.opt_out_capturing();
      posthog.capture("while opted out");
      posthog.opt_in_capturing();
    });
    lines.push({ forbidden: "while opted out" });
    await capture("after opting in");

    // The page is left at once, so only a beacon can bring these.
    await page.evaluate((next) => {
      const posthog = (window as any).posthog;
      for (let index = 0; index < 5; index++) posthog.capture("at exit", { index });
      location.href = next;
    }, `${site}/left`);
    for (let index = 0; index < 5; index++) lines.push({ sent: { event: "at exit", distinct_id: user, properties: { index } } });
    await page.waitForURL("**/left");
    await page.waitForTimeout(1500);
    lines.push({ done: true });
  } finally {
    await context.close();
  }
  return lines;
}
