// Started by retry_probe.mjs.
const path = require('node:path')
const { createRequire } = require('node:module')
const [root, base, names] = process.argv.slice(2)
const req = createRequire(path.join(path.resolve(root), 'x.js'))
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const silent = { on() {} }
process.on('unhandledRejection', () => {})
console.error = console.warn = () => {}

async function probe(name, make, wait) {
    const host = `${base}/~${name}`
    const ph = make(host)
    ph.on?.('error', () => {})
    ph.capture(name.startsWith('lite') ? 'probe' : { distinctId: 'user-1', event: 'probe' })
    await sleep(200)
    await ph.flush().catch(() => {})
    await sleep(wait)
    await fetch(host + '/__recover')
    ph.capture(name.startsWith('lite') ? 'second' : { distinctId: 'user-1', event: 'second' })
    await sleep(200)
    await ph.flush().catch(() => {})
    await sleep(500)
}
async function main() {
    const { PostHog } = req('posthog-node')
    const { PostHog: Old } = req('posthog-node-old')
    const Lite = req('posthog-js-lite').default ?? req('posthog-js-lite').PostHog
    const token = 'phc_fixture_project_token'
    const o = (host) => ({ host, flushAt: 1000, flushInterval: 600000 })
    await Promise.all(names.split(',').flatMap((n) => [
        probe(`node6_${n}`, (h) => new PostHog(token, o(h)), 3000),
        probe(`node4_${n}`, (h) => new Old(token, o(h)), 3000),
        probe(`lite_${n}`, (h) => new Lite(token, { ...o(h), persistence: 'memory', captureHistoryEvents: false }), 3000),
    ]))
    process.exit(0)
}
main()
