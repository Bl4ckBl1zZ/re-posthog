// Usage: node node_runner.cjs <dir with node_modules> <base url>
// Runs posthog-node (current and 4.18.0) and posthog-js-lite. All data is synthetic.
const path = require('node:path')
const { createRequire } = require('node:module')
const [root, base] = process.argv.slice(2)
const req = createRequire(path.join(path.resolve(root), 'x.js'))
const TOKEN = 'phc_fixture_project_token'
const SECRET = 'phs_fixture_secret_key'
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const track = (ph) => {
    ph.capture({ distinctId: 'user-1', event: 'signup', properties: { plan: 'pro', $set: { email: 'ada@example.com' }, $set_once: { first_plan: 'free' } } })
    ph.capture({ distinctId: 'user-1', event: 'grouped', groups: { organization: 'acme' } })
    ph.capture({ distinctId: 'user-1', event: 'backdated', timestamp: new Date('2025-01-02T03:04:05.678Z') })
    ph.identify({ distinctId: 'user-1', properties: { email: 'ada@example.com' } })
    ph.alias({ distinctId: 'user-1', alias: 'anon-1' })
    ph.groupIdentify({ groupType: 'organization', groupKey: 'acme', properties: { name: 'Acme' }, distinctId: 'user-1' })
}

async function main() {
    const { PostHog } = req('posthog-node')
    const { PostHog: Old } = req('posthog-node-old')
    const jobs = {
        async 'node-basic'(host) { const ph = new PostHog(TOKEN, { host, flushInterval: 0 }); track(ph); await ph.shutdown() },
        async 'node-uncompressed'(host) { const ph = new PostHog(TOKEN, { host, disableCompression: true }); track(ph); await ph.shutdown() },
        async 'node-historical'(host) {
            const ph = new PostHog(TOKEN, { host, historicalMigration: true })
            ph.capture({ distinctId: 'user-1', event: 'imported', timestamp: new Date('2020-01-01T00:00:00Z') })
            await ph.shutdown()
        },
        async 'node-personless'(host) {
            const ph = new PostHog(TOKEN, { host })
            ph.capture({ distinctId: 'user-1', event: 'anonymous view', properties: { $process_person_profile: false, $session_id: '0197c5a0-0000-7000-8000-000000000002' } })
            await ph.shutdown()
        },
        async 'node-retry-503'(host) { const ph = new PostHog(TOKEN, { host }); ph.capture({ distinctId: 'user-1', event: 'retried' }); await ph.shutdown(15000) },
        async 'node-flags'(host) {
            const ph = new PostHog(TOKEN, { host })
            const o = { groups: { organization: 'acme' }, personProperties: { plan: 'pro' }, groupProperties: { organization: { size: '10' } } }
            await ph.getAllFlagsAndPayloads('user-1', o)
            await ph.getFeatureFlag('beta', 'user-1', o)
            await ph.shutdown()
        },
        async 'node-local-evaluation'(host) {
            const ph = new PostHog(TOKEN, { host, personalApiKey: SECRET, featureFlagsPollingInterval: 100000 })
            await ph.reloadFeatureFlags()
            await ph.getFeatureFlag('beta', 'user-1', { personProperties: { plan: 'pro' } })
            await ph.getFeatureFlag('remote-only', 'user-1', { personProperties: { plan: 'pro' } })
            await ph.reloadFeatureFlags()
            await ph.getRemoteConfigPayload('beta')
            await ph.shutdown()
        },
        async 'node-old'(host) {
            const ph = new Old(TOKEN, { host, flushInterval: 0 })
            track(ph)
            await ph.getAllFlagsAndPayloads('user-1', { groups: { organization: 'acme' }, personProperties: { plan: 'pro' } })
            await ph.shutdown()
        },
        async 'node-old-local-evaluation'(host) {
            const ph = new Old(TOKEN, { host, personalApiKey: 'phx_fixture_personal_key' })
            await ph.reloadFeatureFlags()
            await ph.getFeatureFlag('beta', 'user-1', { personProperties: { plan: 'pro' } })
            await ph.shutdown()
        },
        async 'lite-basic'(host) { await lite(host) },
        async 'lite-retry-503'(host) { await lite(host, true) },
    }
    async function lite(host, short) {
        const Lite = req('posthog-js-lite').default ?? req('posthog-js-lite').PostHog
        const ph = new Lite(TOKEN, { host, persistence: 'memory', flushAt: 1000, flushInterval: 60000, fetchRetryDelay: 100, captureHistoryEvents: false })
        ph.capture('lite event', { plan: 'pro' })
        if (!short) {
            ph.identify('user-1', { email: 'ada@example.com' })
            ph.group('organization', 'acme', { name: 'Acme' })
        }
        await sleep(300)
        await ph.flush()
        await ph.shutdown()
    }
    const results = await Promise.all(Object.entries(jobs).map(async ([name, job]) => {
        try { await Promise.race([job(`${base}/~${name}`), sleep(40000).then(() => { throw new Error('timeout') })]); return `${name}: ok` }
        catch (e) { return `${name}: FAILED ${e.stack}` }
    }))
    console.log(results.join('\n'))
    process.exit(results.some((r) => r.includes('FAILED')) ? 1 : 0)
}
main()
