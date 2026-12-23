// posthog-js in Chromium, a page per address, ten events a second. With CLOSING=1 also pages
// that people leave right after an event (`closing` in place of `js`): the browser sends that
// event once, and nothing can send it again. Usage: browser.mjs <token> <file> <port> <name>=<url>...
import { appendFileSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
const { chromium } = createRequire(process.env.SDK_DIR + "/")("playwright-core");
const [token, file, port, ...ways] = process.argv.slice(2);
const script = readFileSync(`${process.env.SDK_DIR}/node_modules/posthog-js/dist/module.js`);
createServer((request, response) => {
  const type = request.url === "/module.js" ? "application/javascript" : "text/html";
  response.writeHead(200, { "content-type": type }).end(type === "text/html" ? "<!doctype html><title>Shop</title><h1>Shop</h1>" : script);
}).listen(+port, "127.0.0.1");
let stop = false;
process.on("SIGTERM", () => (stop = true));
const browser = await chromium.launch({ handleSIGTERM: false, args: ["--ignore-certificate-errors"] });
await Promise.all(ways.map(async (way) => {
  const [name, url] = [way.slice(0, way.indexOf("=")), way.slice(way.indexOf("=") + 1)];
  // The certificate of a test. The switch above is for what a page sends after it was left.
  const context = await browser.newContext({ ignoreHTTPSErrors: true });
  const open = async (page) => {
    await page.goto(`http://127.0.0.1:${port}/`);
    await page.evaluate(async ({ token, url }) => {
      const { default: posthog } = await import("/module.js");
      window.posthog = posthog;
      posthog.init(token, { api_host: url, opt_out_useragent_filter: true, capture_pageview: false, capture_pageleave: false, autocapture: false, disable_session_recording: true });
    }, { token, url });
    return page;
  };
  const page = await open(await context.newPage());
  const closing = (async () => {
    const page = process.env.CLOSING && (await context.newPage());
    for (let n = 0; page && !stop; n++) {
      await open(page);
      await page.evaluate(({ name, n }) => void window.posthog.capture("gap", { way: `${name}-closing`, n }), { name, n });
      appendFileSync(file, `sent ${name}-closing ${n} ${Date.now()}\n`);
      await page.goto("about:blank");
    }
  })();
  for (let n = 0; !stop; n++) {
    await page.evaluate(({ name, n }) => void window.posthog.capture("gap", { way: `${name}-js`, n }), { name, n });
    appendFileSync(file, `sent ${name}-js ${n} ${Date.now()}\n`);
    await new Promise((done) => setTimeout(done, 100));
  }
  await closing;
  // It tries again after 3 seconds, then 6 ...
  await new Promise((done) => setTimeout(done, 8_000));
}));
await browser.close();
process.exit(0);
