// Runs the real posthog-js in headless Edge/Chrome, on a page whose origin differs from the API host.
// Usage: node web_runner.mjs <browser.exe> <empty profile dir> <base url> [old]
import http from 'node:http'
import { spawn } from 'node:child_process'

const [browser, profile, base, old] = process.argv.slice(2)
const PAGE_PORT = old ? 21012 : 21010
const CDP_PORT = old ? 21013 : 21011
const TOKEN = 'phc_fixture_project_token'
const UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/160.0.0.0 Safari/537.36'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const act = `
  posthog.capture('custom event', { plan: 'pro', nested: { a: [1, 'two', null] }, emoji: '\u{1F994}' });
  document.getElementById('buy').click();
  posthog.identify('user-1', { email: 'ada@example.com' }, { first_seen: '2025-01-01' });
  posthog.alias('alias-1');
  posthog.group('organization', 'acme', { name: 'Acme' });
  posthog.setPersonProperties({ plan: 'pro' });
  posthog.capture('after identify', { $set: { a: 1 } });`
const change = `
  for (let i = 0; i < 5; i++) { const p = document.createElement('p'); p.textContent = 'row ' + i; document.body.append(p) }
  document.getElementById('buy').click();`

const SCENARIOS = old
    ? {
          'web-old': { config: {}, script: act + change },
          'web-old-uncompressed': { config: { disable_compression: true }, script: act },
      }
    : {
          'web-basic': { config: {}, script: act },
          'web-uncompressed': { config: { disable_compression: true }, script: act },
          'web-base64': { config: {}, script: act },
          'web-legacy-endpoint': { config: {}, script: `posthog.capture('custom event')` },
          'web-retry-503': { config: { autocapture: false, capture_pageleave: false }, script: `posthog.capture('retried')`, wait: 9000 },
          'web-surveys': { config: {}, script: `posthog.getSurveys(() => {}, true); posthog.getEarlyAccessFeatures(() => {}, true); posthog.updateEarlyAccessFeatureEnrollment('beta', true)` },
          'web-cookieless': { config: { cookieless_mode: 'always' }, script: `posthog.capture('custom event')` },
          'web-personless': { config: { person_profiles: 'never' }, script: `posthog.capture('custom event')` },
          'web-no-remote-config': { config: { advanced_disable_flags: true }, script: `posthog.capture('custom event')` },
          'web-replay': { config: {}, script: change + `posthog.identify('user-1');`, wait: 6000 },
          'web-replay-uncompressed': { config: { disable_compression: true, session_recording: { compress_events: false } }, script: change, wait: 6000 },
      }

const page = (name) => `<!doctype html><title>Fixture page</title><h1>Fixture</h1><button id="buy" class="cta big">Buy now</button><input value="typed text">
<script>window.posthog=[];posthog._i=[];posthog.__SV=1;posthog.people=[];
posthog.init=function(t,c,n){posthog._i.push([t,c,n||'posthog'])};
posthog.init(${JSON.stringify(TOKEN)}, Object.assign({api_host:${JSON.stringify(base + '/~' + name)},loaded:()=>{window.__loaded=1}}, ${JSON.stringify(SCENARIOS[name].config)}))</script>
<script async crossorigin="anonymous" src="${base}/~${name}/static/array.js"></script>`

const server = http.createServer((req, res) => {
    const name = new URL(req.url, 'http://x').pathname.slice(1)
    res.writeHead(SCENARIOS[name] ? 200 : 404, { 'content-type': 'text/html; charset=utf-8' })
    res.end(SCENARIOS[name] ? page(name) : '')
})
await new Promise((r) => server.listen(PAGE_PORT, '127.0.0.1', r))

const proc = spawn(browser, [
    '--headless=new', `--remote-debugging-port=${CDP_PORT}`, `--user-data-dir=${profile}`, `--user-agent=${UA}`, '--no-first-run',
    '--disable-extensions', '--disable-sync', '--disable-background-networking', '--disable-component-update',
    '--disable-blink-features=AutomationControlled', '--lang=en-US', 'about:blank',
], { stdio: 'ignore' })

let version
for (let i = 0; i < 60 && !version; i++) {
    await sleep(250)
    version = await fetch(`http://127.0.0.1:${CDP_PORT}/json/version`).then((r) => r.json()).catch(() => null)
}
if (!version) throw new Error('browser did not start')
const ws = new WebSocket(version.webSocketDebuggerUrl)
await new Promise((r, j) => { ws.onopen = r; ws.onerror = j })
let id = 0
const pending = new Map()
ws.onmessage = ({ data }) => {
    const m = JSON.parse(data)
    if (pending.has(m.id)) { const [ok, no] = pending.get(m.id); pending.delete(m.id); m.error ? no(new Error(m.error.message)) : ok(m.result) }
}
const cdp = (method, params = {}, sessionId) => new Promise((ok, no) => { pending.set(++id, [ok, no]); ws.send(JSON.stringify({ id, method, params, sessionId })) })

async function run(name) {
    // Own browser context: separate storage per scenario, so all of them can run at the same time.
    const { browserContextId } = await cdp('Target.createBrowserContext')
    const { targetId } = await cdp('Target.createTarget', { url: 'about:blank', browserContextId })
    const { sessionId } = await cdp('Target.attachToTarget', { targetId, flatten: true })
    const js = async (expression) => {
        const r = await cdp('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: true }, sessionId)
        if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
        return r.result.value
    }
    await cdp('Emulation.setTimezoneOverride', { timezoneId: 'UTC' }, sessionId)
    await cdp('Emulation.setFocusEmulationEnabled', { enabled: true }, sessionId)
    await cdp('Page.enable', {}, sessionId)
    await cdp('Page.navigate', { url: `http://127.0.0.1:${PAGE_PORT}/${name}?utm_source=fixture&gclid=abc` }, sessionId)
    for (let i = 0; !(await js('!!window.__loaded')); i++) { if (i > 60) throw new Error('posthog never loaded'); await sleep(250) }
    await sleep(2000)
    await js(SCENARIOS[name].script + ';0')
    await sleep(SCENARIOS[name].wait ?? 4500)
    await js(`posthog.capture('just before unload');0`)
    await cdp('Page.navigate', { url: 'about:blank' }, sessionId)
    await sleep(1500)
    await cdp('Target.closeTarget', { targetId })
}
const names = Object.keys(SCENARIOS)
const results = await Promise.allSettled(names.map(run))
results.forEach((r, i) => console.log(`${names[i]}: ${r.status === 'fulfilled' ? 'ok' : 'FAILED ' + r.reason.stack}`))
console.log(version.Browser)
await cdp('Browser.close').catch(() => {})
proc.kill()
process.exit(results.some((r) => r.status === 'rejected') ? 1 : 0)
