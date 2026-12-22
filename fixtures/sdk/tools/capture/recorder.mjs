// Records every request an SDK makes and answers like a small PostHog would.
// Usage: node recorder.mjs <out.jsonl> [port=21000] [posthog-js dist dir]
//
// The path prefix `/~<scenario>` selects a scenario, so `host = http://127.0.0.1:21000/~name` is all a runner
// has to set. Scenario names in MODES change the answers. The recorder exits on GET /__stop.
import http from 'node:http'
import fs from 'node:fs'
import path from 'node:path'
import zlib from 'node:zlib'

const [out, port = '21000', dist] = process.argv.slice(2)
const log = fs.createWriteStream(out, { flags: 'w' })
const failures = new Map()

export const FLAG = {
    id: 1, team_id: 1, name: 'Beta', key: 'beta', active: true, deleted: false, version: 3,
    ensure_experience_continuity: false, evaluation_runtime: 'all', bucketing_identifier: null,
    evaluation_contexts: [], has_experiment: false,
    filters: {
        groups: [{ properties: [{ key: 'plan', type: 'person', value: ['pro'], operator: 'exact' }], rollout_percentage: 100, variant: null }],
        multivariate: { variants: [{ key: 'control', rollout_percentage: 0 }, { key: 'test', rollout_percentage: 100 }] },
        payloads: { test: '{"color":"blue"}' },
    },
}
const REMOTE_ONLY = { ...FLAG, id: 2, key: 'remote-only', filters: { groups: [{ properties: [{ key: 'id', type: 'cohort', value: 99, operator: 'in' }], rollout_percentage: 100 }] } }

const evaluated = (key, enabled, variant, payload = null, id = 1) => ({
    key, enabled, variant,
    reason: { code: enabled ? 'condition_match' : 'no_condition_match', condition_index: 0, description: enabled ? 'Matched condition set 1' : 'No matching condition set' },
    metadata: { id, version: 3, description: null, payload, has_experiment: false },
})
const FLAGS = {
    beta: evaluated('beta', true, 'test', '{"color":"blue"}'),
    'remote-only': evaluated('remote-only', true, null, null, 2),
    off: evaluated('off', false, null, null, 3),
}
const recording = {
    endpoint: '/s/', consoleLogRecordingEnabled: true, recorderVersion: 'v2', minimumDurationMilliseconds: null,
    networkPayloadCapture: null, masking: null, urlBlocklist: [], scriptConfig: null, recordCanvas: false, canvasFps: null,
    canvasQuality: null, version: 1, sampleRate: null, linkedFlag: null, urlTriggers: [], eventTriggers: [], triggerMatchType: null,
}
const config = (mode) => ({
    supportedCompression: mode.noGzip ? [] : ['gzip', 'gzip-js'],
    hasFeatureFlags: true, captureDeadClicks: false, capturePerformance: false, autocapture_opt_out: false,
    autocaptureExceptions: false, analytics: { endpoint: mode.legacyEndpoint ? '/e/' : '/i/v0/e/' }, elementsChainAsString: true,
    errorTracking: { autocaptureExceptions: false, suppressionRules: [] }, logs: { captureConsoleLogs: false },
    sessionRecording: mode.replay ? recording : false, heatmaps: false, conversations: false, surveys: mode.surveys ?? false,
    productTours: false, defaultIdentifiedOnly: true, siteApps: [],
})
const MODES = {
    'web-replay': { replay: true }, 'web-replay-uncompressed': { replay: true },
    'web-base64': { noGzip: true }, 'web-legacy-endpoint': { legacyEndpoint: true }, 'web-surveys': { surveys: true },
    'web-old': { replay: true, legacyEndpoint: true },
}
// Scenarios whose first matching request fails, to capture the retry.
const FAIL_ONCE = {
    'web-retry-503': [/\/e\/$/, 503], 'node-retry-503': [/analytics\/events$/, 503], 'python-retry-503': [/analytics\/events$/, 503],
    'lite-retry-503': [/\/batch\/$/, 503],
}

const cors = (req) => ({
    'access-control-allow-origin': req.headers.origin ?? '*',
    'access-control-allow-credentials': 'true',
    vary: 'origin, access-control-request-method, access-control-request-headers',
})

const decode = (body, encoding) => {
    try {
        if (encoding === 'gzip' || (body[0] === 0x1f && body[1] === 0x8b)) body = zlib.gunzipSync(body)
        else if (encoding === 'deflate') body = zlib.inflateSync(body)
        else if (encoding === 'br') body = zlib.brotliDecompressSync(body)
        else if (encoding === 'zstd' && zlib.zstdDecompressSync) body = zlib.zstdDecompressSync(body)
        return JSON.parse(body.toString('utf8'))
    } catch {
        return null
    }
}

const server = http.createServer(async (req, res) => {
    const chunks = []
    for await (const c of req) chunks.push(c)
    const body = Buffer.concat(chunks)
    const receivedAt = new Date().toISOString()
    const full = new URL(req.url, 'http://x')
    if (full.pathname === '/__stop') {
        res.end('ok')
        log.end(() => process.exit(0))
        return
    }
    const m = full.pathname.match(/^\/~([^/]+)(\/.*)?$/)
    const scenario = m ? m[1] : 'none'
    const p = m ? m[2] || '/' : full.pathname
    const mode = MODES[scenario] ?? {}
    const send = (status, headers, payload) => {
        const data = payload === undefined ? Buffer.alloc(0) : Buffer.isBuffer(payload) ? payload : Buffer.from(typeof payload === 'string' ? payload : JSON.stringify(payload))
        const h = { ...cors(req), ...(payload !== undefined && !Buffer.isBuffer(payload) ? { 'content-type': 'application/json' } : {}), ...headers }
        res.writeHead(status, h)
        res.end(data)
        if (p.startsWith('/static/') || p === '/favicon.ico') return
        log.write(JSON.stringify({
            scenario, received_at: receivedAt, method: req.method, path: p, query: [...full.searchParams], headers: req.headers,
            body_base64: body.toString('base64'), response: { status, headers: h, body: Buffer.isBuffer(payload) ? '<binary>' : data.toString() },
        }) + '\n')
    }

    if (p.startsWith('/static/')) {
        const file = path.join(dist ?? '.', path.basename(p))
        if (dist && fs.existsSync(file)) return send(200, { 'content-type': 'application/javascript' }, fs.readFileSync(file))
        return send(404, {})
    }
    if (req.method === 'OPTIONS') {
        return send(200, {
            'access-control-allow-methods': 'GET,POST,OPTIONS',
            'access-control-allow-headers': req.headers['access-control-request-headers'] ?? '*',
        })
    }
    const fail = FAIL_ONCE[scenario]
    if (fail && fail[0].test(p) && !failures.has(scenario)) {
        failures.set(scenario, 1)
        return send(fail[1], { 'content-type': 'text/plain', 'retry-after': '1' }, 'transient error, please retry')
    }
    if (/^\/i\/v1\/(analytics|ai)\/events\/?$/.test(p)) {
        const parsed = decode(body, req.headers['content-encoding'])
        return send(200, {}, { results: Object.fromEntries((parsed?.batch ?? []).map((e) => [e.uuid, { result: 'ok' }])) })
    }
    if (/^\/array\/[^/]+\/config$/.test(p)) return send(200, { 'cache-control': 'public, max-age=300' }, config(mode))
    if (/^\/array\/[^/]+\/config\.js$/.test(p)) {
        const token = p.split('/')[2]
        const js = `(function(){window._POSTHOG_REMOTE_CONFIG=window._POSTHOG_REMOTE_CONFIG||{};window._POSTHOG_REMOTE_CONFIG[${JSON.stringify(token)}]={config:${JSON.stringify(config(mode))},siteApps:[]}})();`
        return send(200, { 'content-type': 'application/javascript' }, js)
    }
    if (/^\/(flags|decide)\/?$/.test(p)) {
        const v = Number(full.searchParams.get('v') ?? 1)
        const extra = p.startsWith('/decide') || full.searchParams.get('config') === 'true' ? config(mode) : {}
        const base = { errorsWhileComputingFlags: false, requestId: '0197c5a0-0000-7000-8000-00000000f1a6', evaluatedAt: Date.now(), ...extra }
        if (p.startsWith('/decide') && v < 4) {
            return send(200, {}, { ...base, featureFlags: { beta: 'test', 'remote-only': true, off: false }, featureFlagPayloads: { beta: '{"color":"blue"}' } })
        }
        return send(200, {}, { ...base, flags: FLAGS })
    }
    if (/^\/(flags\/definitions|api\/feature_flag\/local_evaluation)\/?$/.test(p)) {
        if (req.headers['if-none-match'] === 'W/"fixture-1"') return send(304, { etag: 'W/"fixture-1"' })
        return send(200, { etag: 'W/"fixture-1"' }, {
            flags: [FLAG, REMOTE_ONLY], group_type_mapping: { 0: 'organization' }, cohorts: {}, minimal_flag_called_events: false,
            property_matching_version: 1, null_counts_as_not_set: false, timezone: 'UTC',
        })
    }
    if (/\/remote_config\/?$/.test(p)) return send(200, {}, JSON.stringify('{"color":"blue"}'))
    if (/^\/api\/surveys\/?$/.test(p)) return send(200, {}, { surveys: [] })
    if (/^\/api\/early_access_features\/?$/.test(p)) return send(200, {}, { earlyAccessFeatures: [] })
    if (/^\/api\/web_experiments\/?$/.test(p)) return send(200, {}, { experiments: [] })
    if (/^\/i\/v1\/(logs|traces|metrics)$/.test(p)) return send(200, {}, {})
    return send(200, {}, { status: 'Ok' })
})
server.listen(Number(port), '127.0.0.1', () => console.log(`recording on ${port}`))
