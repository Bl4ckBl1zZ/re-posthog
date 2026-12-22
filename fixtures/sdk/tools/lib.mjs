// Shared by the generator and the validator. No dependencies: Node 22.15 or newer.
import crypto from 'node:crypto'
import zlib from 'node:zlib'

const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/='

/** lz-string's decompressFromBase64 (LZ78 over UTF-16 units, 6 bits per character, least significant bit first). */
export function lz64(input) {
    const codes = [...input.replace(/\s/g, '')].map((c) => B64.indexOf(c))
    let pos = 0
    let mask = 32
    const bits = (n) => {
        let out = 0
        for (let i = 0; i < n; i++) {
            if (pos >= codes.length) throw new Error('lz64: truncated input')
            if (codes[pos] & mask) out |= 1 << i
            mask >>= 1
            if (!mask) { mask = 32; pos++ }
        }
        return out
    }
    const literal = (kind) => String.fromCharCode(bits(kind ? 16 : 8))
    const dict = [null, null, null]
    const first = bits(2)
    if (first === 2) return ''
    let prev = literal(first)
    dict.push(prev)
    let out = prev
    let width = 3
    let grow = 4
    const step = () => { if (--grow === 0) grow = 2 ** width++ }
    for (;;) {
        let c = bits(width)
        if (c === 2) return out
        if (c < 2) { dict.push(literal(c)); c = dict.length - 1; step() }
        const entry = dict[c] ?? (c === dict.length ? prev + prev[0] : null)
        if (entry === null) throw new Error('lz64: bad code')
        out += entry
        dict.push(prev + entry[0])
        step()
        prev = entry
    }
}

export const bodyBytes = (request) =>
    request.body_encoding === 'none' ? Buffer.alloc(0)
    : request.body_encoding === 'base64' ? Buffer.from(request.body, 'base64')
    : Buffer.from(request.body, 'utf8')

const looksBase64 = (s) => s.length > 0 && s.length % 4 === 0 && /^[A-Za-z0-9+/=]+$/.test(s)

/** Body of a request as JSON. Follows "Decoding order" in docs/compat/sdk/capture-v0.md. Throws when it cannot. */
export function decodeRequest(request, parse = JSON.parse) {
    const query = new Map(request.query)
    const header = (n) => request.headers[n] ?? ''
    let bytes = query.get('data') ? Buffer.from(query.get('data')) : bodyBytes(request)
    const encoding = header('content-encoding').toLowerCase()
    if (encoding === 'deflate') bytes = zlib.inflateSync(bytes)
    if (encoding === 'br') bytes = zlib.brotliDecompressSync(bytes)
    if (encoding === 'zstd') bytes = zlib.zstdDecompressSync(bytes)
    let hint = query.get('compression') ?? ''
    if (header('content-type') === 'application/x-www-form-urlencoded' && !query.get('data')) {
        const form = new URLSearchParams(bytes.toString('utf8'))
        if (!form.get('data')) throw new Error('no data field in form')
        bytes = Buffer.from(form.get('data').replaceAll(' ', '+'))
        hint ||= form.get('compression') ?? ''
    }
    hint = (hint || encoding).toLowerCase()
    if (['lz64', 'lz-string'].includes(hint)) return parse(lz64(bytes.toString('latin1')))
    if (!(bytes[0] === 0x1f && bytes[1] === 0x8b) && looksBase64(bytes.toString('latin1'))) bytes = Buffer.from(bytes.toString('latin1'), 'base64')
    if (bytes[0] === 0x1f && bytes[1] === 0x8b) bytes = zlib.gunzipSync(bytes)
    else if (['gzip', 'gzip-js'].includes(hint)) throw new Error('not gzip data')
    let text = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
    if (looksBase64(text)) text = Buffer.from(text, 'base64').toString('utf8')
    return parse(text)
}

/** JSON.parse that keeps integers above 2^53, and 5.0, as written. */
export const parseExact = (text) => JSON.parse(text, (k, v, { source }) =>
    typeof v === 'number' && Number.isInteger(v) && (!Number.isSafeInteger(v) || /\D/.test(source.slice(1))) ? JSON.rawJSON(source) : v)

/** Strings inside a "cv" replay item: gzip bytes, one per character. */
export const decodeSnapshotString = (s) => JSON.parse(zlib.gunzipSync(Buffer.from(s, 'latin1')).toString('utf8'))
export function decodeSnapshotItem(item) {
    if (!item?.cv) return item
    const data = typeof item.data === 'string' ? decodeSnapshotString(item.data)
        : Object.fromEntries(Object.entries(item.data).map(([k, v]) =>
            [k, typeof v === 'string' && ['texts', 'attributes', 'removes', 'adds'].includes(k) ? decodeSnapshotString(v) : v]))
    const { cv, ...rest } = item
    return { ...rest, data }
}

/** Rollout hash: first 15 hex digits of SHA-1 over 0xfffffffffffffff. */
export const flagHash = (prefix, identifier, salt) =>
    Number(BigInt('0x' + crypto.createHash('sha1').update(prefix + identifier + salt).digest('hex').slice(0, 15))) / 0xfffffffffffffff

const DIRS = [
    [/^\/i\/v1\/analytics\/events/, 'i-v1-analytics-events'], [/^\/i\/v0\/e/, 'i-v0-e'], [/^\/batch/, 'batch'], [/^\/e(\/|$)/, 'e'],
    [/^\/capture/, 'capture'], [/^\/track/, 'track'], [/^\/engage/, 'engage'], [/^\/s(\/|$)/, 's'], [/^\/flags\/definitions/, 'flags-definitions'],
    [/^\/api\/feature_flag\/local_evaluation/, 'flags-definitions'], [/^\/flags/, 'flags'], [/^\/decide/, 'decide'],
    [/remote_config\/?$/, 'remote-config'], [/^\/array\/[^/]+\/config$/, 'array-config'], [/^\/api\/surveys/, 'surveys'],
    [/^\/api\/early_access_features/, 'early-access-features'],
]
export const endpointDir = (path) => DIRS.find(([re]) => re.test(path))?.[1] ?? 'other'
