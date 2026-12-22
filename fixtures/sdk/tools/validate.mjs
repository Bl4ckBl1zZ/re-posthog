// Checks every fixture: schema, decoding of every body, flag hashes (own implementation), and that no real data slipped in.
// Usage: node fixtures/sdk/tools/validate.mjs
import fs from 'node:fs'
import path from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { fileURLToPath } from 'node:url'
import { bodyBytes, decodeRequest, decodeSnapshotItem, endpointDir, flagHash } from './lib.mjs'

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), '..')
const schema = JSON.parse(fs.readFileSync(path.join(ROOT, 'schema.json'), 'utf8'))
const typeOf = (v) => (v === null ? 'null' : Array.isArray(v) ? 'array' : Number.isInteger(v) ? 'integer' : typeof v)

/** The JSON Schema keywords that schema.json uses. */
function check(s, v, at, errors) {
    const t = typeOf(v)
    const fail = (m) => errors.push(`${at || '.'}: ${m}`)
    if (s.type && ![].concat(s.type).some((x) => x === t || (x === 'number' && t === 'integer'))) return fail(`is ${t}, expected ${s.type}`)
    if ('const' in s && v !== s.const) fail(`must be ${s.const}`)
    if (s.enum && !s.enum.includes(v)) fail(`must be one of ${s.enum}`)
    if (s.pattern && !new RegExp(s.pattern).test(v)) fail(`does not match ${s.pattern}`)
    if (t === 'array') {
        if (v.length < (s.minItems ?? 0) || v.length > (s.maxItems ?? Infinity)) fail('wrong length')
        if (s.items) v.forEach((x, i) => check(s.items, x, `${at}[${i}]`, errors))
    }
    if (t === 'object') {
        for (const k of s.required ?? []) if (!(k in v)) fail(`${k} is missing`)
        for (const [k, x] of Object.entries(v)) {
            const sub = s.properties?.[k] ?? s.additionalProperties
            if (sub === false) fail(`${k} is not allowed`)
            else if (sub && sub !== true) check(sub, x, `${at}.${k}`, errors)
        }
    }
}

const NEEDS = { http: ['endpoint', 'server_time', 'request'], flag_hash: ['input'], property_match: ['input'], flag_evaluation: ['input'] }
const stats = { files: 0, bodies: 0, undecodable: 0, snapshotItems: 0, compressedItems: 0, hashes: 0, events: 0 }
const table = {}

function validate(file, c, errors) {
    check(schema, c, '', errors)
    if (errors.length) return
    if (path.basename(file) !== c.name + '.json') errors.push('name differs from the file name')
    for (const k of NEEDS[c.kind]) if (!(k in c)) errors.push(`${k} is missing for ${c.kind}`)
    if (c.origin === 'captured' && !c.sdk) errors.push('captured without sdk')
    if (c.kind === 'flag_hash') {
        stats.hashes++
        const { prefix, identifier, salt } = c.input
        if (flagHash(prefix, identifier, salt) !== c.expected.hash) errors.push(`hash is ${flagHash(prefix, identifier, salt)}, expected ${c.expected.hash}`)
    }
    if (c.kind === 'property_match' && !['match', 'error', 'parse_error'].some((k) => k in c.expected)) errors.push('no expected result')
    if (c.kind === 'flag_evaluation' && !['v2', 'status', 'parse_error'].some((k) => k in c.expected)) errors.push('no expected result')
    if (c.kind !== 'http') {
        if (c.expected.origin !== 'reference-executed') errors.push('the reference must have been executed')
        return
    }

    const r = c.request
    if (endpointDir(r.path) !== c.endpoint || path.basename(path.dirname(file)) !== c.endpoint) errors.push('endpoint does not fit the path or folder')
    if (c.expected.origin === 'recorder') {
        // Nobody ran the reference for this request, so there must be nothing a test could assert on.
        if (Object.keys(c.expected).length > 1 || c.expected_events) errors.push('expected must hold nothing but origin when only the recorder answered')
        if (!c.answered) errors.push('answered is missing')
    } else {
        for (const k of ['status', 'headers', 'body']) if (!(k in c.expected)) errors.push(`expected.${k} is missing`)
        if (c.answered && c.answered.status < 400) errors.push('answered is only for deliberate failures when the reference was executed')
    }
    if ((r.body_encoding === 'none') !== (r.body === null)) errors.push('body and body_encoding disagree')
    if (r.body_encoding === 'base64' && bodyBytes(r).toString('base64') !== r.body) errors.push('body is not canonical base64')
    stats.events += c.expected_events?.length ?? 0
    if (r.body_encoding === 'none' && !r.query.some(([k]) => k === 'data')) {
        if ('decoded_body' in c) errors.push('decoded_body without a body')
        return
    }
    stats.bodies++
    let body
    try { body = decodeRequest(r) } catch (e) {
        stats.undecodable++
        if (!('decode_error' in c)) errors.push(`body does not decode: ${e.message}`)
        else if (c.origin === 'captured') errors.push('a captured body must decode')
        return
    }
    if (!isDeepStrictEqual(JSON.parse(JSON.stringify(body)), c.decoded_body)) errors.push('decoded_body differs from the body')
    if (c.endpoint === 's' && Array.isArray(body)) for (const e of body) for (const item of [].concat(e.properties?.$snapshot_data ?? [])) {
        if (typeof item !== 'object') continue
        stats.snapshotItems++
        if (item.cv) stats.compressedItems++
        try { decodeSnapshotItem(item) } catch (x) { errors.push(`snapshot item does not decode: ${x.message}`) }
    }
}

let bad = 0
for (const top of ['http', 'flags']) for (const f of fs.readdirSync(path.join(ROOT, top), { recursive: true })) {
    const file = path.join(ROOT, top, f)
    if (!file.endsWith('.json')) continue
    stats.files++
    const text = fs.readFileSync(file, 'utf8')
    const errors = []
    let c = {}
    try { c = JSON.parse(text); validate(file, c, errors) } catch (e) { errors.push(e.stack) }
    // Fixtures use the token names phc_fixture_*, example.com and loopback addresses only.
    for (const m of text.match(/ph[cxs]_[A-Za-z0-9]{20,}/g) ?? []) errors.push(`looks like a real key: ${m.slice(0, 8)}...`)
    const row = (table[c.kind === 'http' ? `http/${c.endpoint}` : `flags/${path.basename(path.dirname(file))}`] ??= { captured: 0, derived: 0, 'expected by reference': 0, 'recorder only': 0 })
    row[c.origin]++
    if (c.expected?.origin === 'reference-executed') row['expected by reference']++
    else row['recorder only']++
    for (const e of errors) { bad++; console.error(`${path.relative(ROOT, file)}: ${e}`) }
}
console.table(table)
console.log(Object.entries(stats).map(([k, v]) => `${k}=${v}`).join(' '))
console.log(bad ? `FAILED: ${bad} problems` : 'OK: every fixture fits the schema and every body decodes')
process.exit(bad ? 1 : 0)
