// Writes every fixture. Usage:
//   node generate.mjs --oracle "<command that runs sdk-oracle>" --flags-server "<command that runs flags_server.sh <work dir>>" [--captures <raw.jsonl>...]
// Uses ports 21020-21022 (capture) and 21030-21032 (flags).
// Without --captures the captured requests already in fixtures/sdk/http are kept and only their expectations are redone.
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import crypto from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import cases, { NOW } from './cases_capture.mjs'
import { hashes, matches, evaluations, requests, calls, project } from './cases_flags.mjs'
import { bodyBytes, decodeRequest, endpointDir, parseExact } from './lib.mjs'

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), '..')
const args = process.argv.slice(2)
const option = (n) => args[args.indexOf(n) + 1]
const [command, ...rest] = option('--oracle').split(' ')
const [serverCommand, ...serverArgs] = option('--flags-server').split(' ')
const BASE = 21020
const FLAGS = 21032
const captures = args.includes('--captures') ? args.slice(args.indexOf('--captures') + 1) : []
const SHAS = {
    'PostHog/posthog': '91bf421c3992a75773e7b2a5194978f76b57fa22',
    'PostHog/posthog-js': 'ac91809bf8df93d12c64957025277a41c9a5e53a',
    'PostHog/posthog-python': '4b57eac8a01da15c8333d20f95291cb5a550f764',
}
const source = (repo, p) => ({ repo, path: p, sha: SHAS[repo] })
const SERVER_SOURCE = {
    'i-v1-analytics-events': 'rust/capture/src/v1', s: 'rust/capture/src/events/recordings.rs', flags: 'rust/feature-flags/src/api/endpoint.rs',
    decide: 'rust/feature-flags/src/api/endpoint.rs', 'flags-definitions': 'rust/feature-flags/src/api/flag_definitions.rs',
    'remote-config': 'rust/feature-flags/src/api', 'array-config': 'posthog/api/remote_config.py', surveys: 'products/surveys/backend/api/survey.py',
    'early-access-features': 'products/early_access_features/backend/api.py',
}
const ANSWERED_BY_FLAGS_SERVER = new Set(['flags', 'decide', 'flags-definitions', 'remote-config'])
const CAPTURE = new Set(['e', 'i-v0-e', 'batch', 'capture', 'track', 'engage', 's', 'i-v1-analytics-events'])
const SDK = [[/^web-old/, 'posthog-js', '1.150.0'], [/^web/, 'posthog-js', '1.467.5'], [/^node-old/, 'posthog-node', '4.18.0'], [/^node/, 'posthog-node', '6.13.3'],
    [/^lite/, 'posthog-js-lite', '4.14.8'], [/^python-old/, 'posthog-python', '3.25.0'], [/^python/, 'posthog-python', '8.20.1']]

const post = (port, p, body) => fetch(`http://127.0.0.1:${port}${p}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body ?? {}) }).then((r) => r.text()).then(parseExact)

function send(port, r) {
    const qs = r.query.map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`).join('&')
    const body = bodyBytes(r)
    return new Promise((ok, no) => {
        const req = http.request({ host: '127.0.0.1', port, method: r.method, path: r.path + (qs ? '?' + qs : ''), headers: { ...r.headers, ...(r.body_encoding === 'none' ? {} : { 'content-length': body.length }) } }, (res) => {
            const chunks = []
            res.on('data', (c) => chunks.push(c)).on('end', () => ok({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks).toString('utf8') }))
        })
        req.on('error', no)
        req.end(body)
    })
}
const clean = (headers) => Object.fromEntries(Object.entries(headers).filter(([k]) => !['date', 'content-length', 'connection', 'keep-alive', 'transfer-encoding'].includes(k)))
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}/g

/** Runs one capture request through the reference router and fills in what it answered and published. */
async function askCapture(c) {
    await post(BASE + 2, '/now', { now: c.server_time })
    await post(BASE + 2, '/drain')
    const res = await send(endpointDir(c.request.path) === 's' ? BASE + 1 : BASE, c.request)
    const events = await post(BASE + 2, '/drain')
    let sent = ''
    try { sent = JSON.stringify(decodeRequest(c.request)).toLowerCase() } catch { /* nothing readable was sent */ }
    // A uuid the server made up is random: replace it, so that fixtures are stable.
    const stable = (x) => parseExact(JSON.stringify(x).replace(UUID, (u) => (sent.includes(u) ? u : '<uuidv7>')))
    if (c.name === 'time-date-only') for (const e of events) e.event.timestamp = '<2025-06-30 at the current UTC time of day>'
    c.expected = { origin: 'reference-executed', status: res.status, headers: clean(res.headers), body: stable(res.body) }
    c.expected_events = stable(events)
}

const decoded = (request) => {
    if (request.body_encoding === 'none' && !request.query.some(([k]) => k === 'data')) return {}
    try { return { decoded_body: decodeRequest(request, parseExact) } } catch (e) { return { decode_error: e.message } }
}
const write = (dir, c) => {
    const file = path.join(ROOT, dir, c.name + '.json')
    if (written.has(file)) throw new Error('duplicate fixture ' + file)
    written.set(file, JSON.stringify({ schema_version: 1, ...c }, null, 2) + '\n')
}
const written = new Map()

// ---- collect the captured requests
const captured = []
if (captures.length) {
    const seen = {}
    for (const f of captures) for (const line of fs.readFileSync(f, 'utf8').trim().split('\n')) {
        const r = JSON.parse(line)
        const dir = endpointDir(r.path)
        const base = `${r.scenario}${r.method === 'OPTIONS' ? '-preflight' : ''}`
        const n = (seen[dir + base] = (seen[dir + base] ?? 0) + 1)
        const body = Buffer.from(r.body_base64, 'base64')
        const asText = body.toString('utf8')
        const text = Buffer.from(asText).equals(body) && !asText.includes('\u0000')
        const [, name, version] = SDK.find(([re]) => re.test(r.scenario))
        const { host, connection, 'content-length': _, ...headers } = r.headers
        captured.push({
            kind: 'http', name: `${base}-${n}`, description: `${name} ${version}, scenario ${r.scenario}, request ${n} of its kind`, endpoint: dir,
            origin: 'captured', sdk: { name, version }, source: name === 'posthog-python' ? source('PostHog/posthog-python', 'posthog/request.py') : source('PostHog/posthog-js', 'packages'),
            server_time: r.received_at,
            request: { method: r.method, path: r.path, query: r.query, headers, body_encoding: !body.length ? 'none' : text ? 'utf8' : 'base64', body: !body.length ? null : text ? asText : r.body_base64 },
            answered: { status: r.response.status, headers: clean(r.response.headers), body: r.response.body },
        })
    }
} else {
    for (const dir of fs.readdirSync(path.join(ROOT, 'http'))) for (const f of fs.readdirSync(path.join(ROOT, 'http', dir))) {
        const { schema_version, decoded_body, decode_error, expected, expected_events, ...c } = JSON.parse(fs.readFileSync(path.join(ROOT, 'http', dir, f), 'utf8'))
        if (c.origin !== 'captured') continue
        captured.push(c)
    }
}
const derived = cases.map((c) => {
    const dir = endpointDir(c.request.path)
    return { kind: 'http', name: c.name, description: c.description, endpoint: dir, origin: 'derived', source: source('PostHog/posthog', SERVER_SOURCE[dir] ?? 'rust/capture/src/v0_endpoint.rs'), ...c }
})

// ---- single functions
const env = { ...process.env, MSYS_NO_PATHCONV: '1' }
const lines = (args, jobs) => {
    const run = spawnSync(command, [...rest, ...args], { input: jobs.map((j) => JSON.stringify(j)).join('\n') + '\n', maxBuffer: 1 << 28, env })
    const answers = run.stdout.toString().trim().split('\n').map((l) => JSON.parse(l))
    if (answers.length !== jobs.length) throw new Error(`oracle ${args[0]} answered ${answers.length} of ${jobs.length}: ${run.stderr}`)
    return answers
}
const answers = lines(['flags'], [
    ...hashes.map((c) => ({ op: 'hash', ...c.input })),
    ...matches.map((c) => ({ op: 'match_property', ...c.input })),
    ...requests.map((c) => ({ op: 'parse_request', body: c.body })),
])
const take = (n) => answers.splice(0, n)
const FM = (p) => ({ origin: 'derived', source: source('PostHog/posthog', `rust/feature-flags/src/${p}`) })
const executed = (a) => ({ origin: 'reference-executed', ...a })
take(hashes.length).forEach((a, i) => write('flags/hash', { kind: 'flag_hash', ...hashes[i], ...FM('flags/flag_matching_utils.rs'), expected: executed(a) }))
take(matches.length).forEach((a, i) => write('flags/match', { kind: 'property_match', description: `Operator ${matches[i].input.filter.operator ?? '(default)'}`, ...matches[i], ...FM('properties/property_matching.rs'), expected: executed(a) }))
const parsed = take(requests.length)

// ---- PostHog's own flags server. Every evaluation case is a project of its own.
const PG = 'postgres://postgres:oracle@127.0.0.1:21030/postgres'
const secure = (key) => 'sha256$' + crypto.createHash('sha256').update(key).digest('hex')
const caseToken = (n) => `phc_fixture_case_${n}`
/** The database rows of a project, from the `input` of a case or from `project`. */
function rowsOf(input, team, token) {
    const at = { team_id: team }
    const rows = { posthog_team: [{ id: team, project_id: team, api_token: token, timezone: input.timezone }], posthog_featureflag: [], posthog_evaluationcontext: [], posthog_featureflagevaluationcontext: [], posthog_experiment: [] }
    for (const { evaluation_tags = [], has_experiment, ...f } of input.flags) {
        rows.posthog_featureflag.push({ ...f, ...at })
        if (has_experiment) rows.posthog_experiment.push({ feature_flag_id: f.id })
        for (const name of evaluation_tags) {
            const id = crypto.randomUUID()
            rows.posthog_evaluationcontext.push({ id, name, ...at })
            rows.posthog_featureflagevaluationcontext.push({ feature_flag_id: f.id, evaluation_context_id: id })
        }
    }
    rows.posthog_cohort = (input.cohorts ?? []).map((c) => ({ ...c, ...at }))
    rows.posthog_grouptypemapping = Object.entries(input.group_type_mapping ?? {}).map(([group_type, group_type_index]) => ({ group_type, group_type_index, project_id: team, ...at }))
    rows.posthog_group = (input.stored_groups ?? []).map((g) => ({ ...g, ...at }))
    const members = Object.entries(input.cohort_memberships ?? {}).filter(([, is]) => is).map(([c]) => ({ cohort_id: Number(c), person_id: team }))
    const keys = Object.entries(input.stored_hash_key_overrides ?? {}).map(([feature_flag_key, hash_key]) => ({ feature_flag_key, hash_key, person_id: team, ...at }))
    if (input.stored_person || members.length || keys.length) {
        rows.posthog_person = [{ id: team, properties: input.stored_person?.properties ?? {}, ...at }]
        rows.posthog_persondistinctid = (input.stored_person?.distinct_ids ?? [input.request.distinct_id]).map((distinct_id) => ({ distinct_id, person_id: team, ...at }))
        rows.posthog_cohortpeople = members
        rows.posthog_featureflaghashkeyoverride = keys
    }
    return rows
}
const main = { rows: rowsOf(project, 1, project.token), team: 1, redis: {
    [`posthog:1:cache/team_tokens/${project.token}/array/config.json`]: JSON.stringify(project.config),
    'posthog:1:cache/teams/1/feature_flags/flags_with_cohorts.json': JSON.stringify(project.definitions),
    'posthog:1:cache/teams/1/feature_flags/flags_with_cohorts.json:etag': project.definitions_etag,
} }
const plain = (team, token) => ({ id: team, project_id: team, api_token: token })
main.rows.posthog_team.push(plain(2, 'phc_fixture_quota_flags'), plain(3, 'phc_fixture_no_definitions'))
main.rows.posthog_projectsecretapikey = [[1, project.secret_key], [3, project.secret_key_of_a_project_without_definitions]].map(([team_id, key]) => ({ id: `key-${team_id}`, team_id, secure_value: secure(key) }))
main.rows.posthog_user = [{ id: 1, current_team_id: 1, is_active: true }]
main.rows.posthog_organizationmembership = [{ user_id: 1, organization_id: '0197c5a0-0000-7000-8000-000000000100' }]
main.rows.posthog_personalapikey = [{ id: 'personal-1', user_id: 1, secure_value: secure(project.personal_key), scopes: ['*'] }]

const server = (action) => {
    const run = spawnSync(serverCommand, [...serverArgs, action], { env, encoding: 'utf8' })
    if (run.status) throw new Error(`flags server ${action}: ${run.stdout}${run.stderr}`)
}
server('start')
const flagAnswers = new Map()
try {
    lines(['load', PG, 'redis://127.0.0.1:21031/'], [main, ...evaluations.map((c, i) => ({ rows: rowsOf(c.input, i + 100, caseToken(i)), team: i + 100 }))])
        .forEach((a, i) => { if (a.error) throw new Error(`${evaluations[i - 1]?.name ?? 'project'}: ${a.error}`) })
    // The server keeps flags and config in hash maps, so their order changes with every answer: sort them.
    const sorted = (v) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, v[k]])) : v)
    const inOrder = (text) => {
        const b = sorted(parseExact(text))
        for (const k of ['flags', 'featureFlags', 'featureFlagPayloads']) if (k in b) b[k] = k === 'featureFlags' && Array.isArray(b[k]) ? b[k].sort() : sorted(b[k])
        return JSON.stringify(b)
    }
    const stableBody = (b) => (/^\{"(errorsWhile|featureFlags|flags)/.test(b) ? inOrder(b) : b).replace(/"requestId":"[^"]*"/, '"requestId":"00000000-0000-0000-0000-000000000000"').replace(/"evaluatedAt":\d+/, '"evaluatedAt":0')
    const askFlags = async (request) => { const r = await send(FLAGS, request); return { status: r.status, headers: clean(r.headers), body: stableBody(r.body) } }
    for (const [i, c] of evaluations.entries()) {
        const out = {}
        for (const [shape, v] of [['v2', '2'], ['v4', '4'], ['legacy', '1']]) {
            const r = await askFlags({ method: 'POST', path: '/flags/', query: [['v', v]], headers: { 'content-type': 'application/json', ...c.input.headers }, body_encoding: 'utf8', body: JSON.stringify({ token: caseToken(i), ...c.input.request }) })
            if (r.status !== 200) { Object.assign(out, { status: r.status, body: r.body }); break }
            out[shape] = parseExact(r.body)
        }
        write('flags/evaluate', { kind: 'flag_evaluation', ...c, ...FM('flags/flag_matching.rs'), expected: executed(out) })
    }
    for (const [i, { body, ...c }] of requests.entries()) {
        const request = { method: 'POST', path: '/flags/', query: [['v', '2']], headers: { 'content-type': 'application/json' }, body_encoding: body ? 'utf8' : 'none', body: body || null }
        write('http/flags', { kind: 'http', endpoint: 'flags', ...c, ...FM('flags/flag_request.rs'), server_time: NOW, request, ...decoded(request),
            expected: executed({ ...(await askFlags(request)), ...('status' in parsed[i] ? {} : { parsed_request: parsed[i] }) }) })
    }
    for (const c of calls) {
        const dir = endpointDir(c.request.path)
        write(`http/${dir}`, { kind: 'http', endpoint: dir, ...c, origin: 'derived', source: source('PostHog/posthog', SERVER_SOURCE[dir]), server_time: NOW, ...decoded(c.request), expected: executed(await askFlags(c.request)) })
    }
    for (const c of captured) if (ANSWERED_BY_FLAGS_SERVER.has(c.endpoint)) flagAnswers.set(c, executed(await askFlags(c.request)))
} finally { server('stop') }

const oracle = spawn(command, [...rest, 'capture', String(BASE)], { stdio: ['ignore', 'ignore', 'pipe'], env })
await new Promise((ok, no) => {
    oracle.stderr.on('data', (d) => String(d).includes('ready') && ok())
    oracle.on('exit', (code) => no(new Error(`oracle stopped: ${code}`)))
    setTimeout(no, 20000, new Error('oracle did not start')).unref()
})
// WSL forwards the port to Windows a moment after it opens.
for (let i = 0; ; i++) {
    try { await post(BASE + 2, '/drain'); break } catch (e) { if (i > 50) throw e }
    await new Promise((r) => setTimeout(r, 200))
}
for (const c of [...derived, ...captured]) {
    Object.assign(c, decoded(c.request))
    if (CAPTURE.has(c.endpoint)) await askCapture(c)
    else c.expected = flagAnswers.get(c) ?? { origin: 'recorder' }
    // Otherwise the recorder's own answer matters only when it was a deliberate failure, which explains the retry after it.
    if (c.expected.origin !== 'recorder' && !(c.answered?.status >= 400)) delete c.answered
    write(`http/${c.endpoint}`, c)
}
oracle.removeAllListeners('exit')
await post(BASE + 2, '/exit').catch(() => {})
for (const top of ['http', 'flags']) fs.rmSync(path.join(ROOT, top), { recursive: true, force: true })
for (const [file, text] of written) {
    fs.mkdirSync(path.dirname(file), { recursive: true })
    fs.writeFileSync(file, text)
}
fs.writeFileSync(path.join(ROOT, 'project.json'), JSON.stringify(project, null, 2) + '\n')
console.log(`${written.size} fixtures written`)
process.exit(0)
