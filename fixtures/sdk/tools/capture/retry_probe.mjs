// Measures what SDKs do under a constant failure. Usage: node retry_probe.mjs <dir with node_modules> <python> <old python>
// Port 21000. Each scenario fails every capture request until its client says /~name/__recover, then answers 200.
// The report shows the attempts, the seconds between them, and whether the event arrived after the recovery.
import http from 'node:http'
import zlib from 'node:zlib'
import { spawn } from 'node:child_process'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const [js, python, oldPython] = process.argv.slice(2)
const HERE = path.dirname(fileURLToPath(import.meta.url))
const FAILURES = {
    503: { status: 503 }, '503-after-1': { status: 503, headers: { 'retry-after': '1' } }, '503-after-30': { status: 503, headers: { 'retry-after': '30' } },
    408: { status: 408 }, 429: { status: 429 }, 404: { status: 404 }, 400: { status: 400 }, 202: { status: 202, body: '{"status":"Ok"}' }, 204: { status: 204 },
    reset: { reset: true }, 'missing-uuid': { status: 200, body: '{"results":{}}' }, 'unknown-result': { status: 200, unknown: true }, 'status-ok': { status: 200, body: '{"status":"Ok"}' },
}
const seen = {}
const server = http.createServer(async (req, res) => {
    const chunks = []
    for await (const c of req) chunks.push(c)
    const [, name, p] = req.url.match(/^\/~([^/]+)(\/[^?]*)/)
    const s = (seen[name] ??= { times: [], bodies: [], recovered: false, delivered: false })
    if (p === '/__recover') { s.recovered = true; return res.end() }
    if (!/\/batch\/?$|analytics\/events\/?$/.test(p)) return res.end('{"flags":{}}')
    let body = Buffer.concat(chunks)
    if (body[0] === 0x1f) body = zlib.gunzipSync(body)
    const batch = JSON.parse(body).batch
    const results = (result) => JSON.stringify({ results: Object.fromEntries(batch.map((e) => [e.uuid, { result }])) })
    if (s.recovered) {
        if (batch.some((e) => e.event === 'probe')) s.delivered = true
        return res.end(p.includes('/i/v1/') ? results('ok') : '{"status":"Ok"}')
    }
    s.times.push(Date.now())
    const f = FAILURES[name.replace(/^[a-z]+\d*_/, '')]
    if (f.reset) return req.socket.destroy()
    res.writeHead(f.status, { 'content-type': 'application/json', ...f.headers })
    res.end(f.status === 204 ? undefined : f.unknown ? results('something-new') : (f.body ?? '{"error":"x"}'))
})
await new Promise((r) => server.listen(21000, '127.0.0.1', r))

const base = 'http://127.0.0.1:21000'
const names = Object.keys(FAILURES).join(',')
const run = (label, cmd, args) => new Promise((ok) => {
    const p = spawn(cmd, args, { stdio: ['ignore', 'ignore', 'pipe'] })
    let err = ''
    p.stderr.on('data', (d) => (err += d))
    p.on('exit', (code) => { if (code) console.log(`${label} exit ${code}\n${err.slice(-1500)}`); ok() })
})
await Promise.all([
    run('node', process.execPath, [path.join(HERE, 'retry_client.cjs'), js, base, names]),
    run('python', python, [path.join(HERE, 'retry_client.py'), base, names, 'python']),
    run('old python', oldPython, [path.join(HERE, 'retry_client.py'), base, names, 'python3']),
])
console.log('client_failure'.padEnd(26), 'attempts', 'seconds between'.padEnd(26), 'arrived after recovery')
for (const [name, s] of Object.entries(seen).sort(([a], [b]) => (a < b ? -1 : 1))) {
    const gaps = s.times.slice(1).map((t, i) => ((t - s.times[i]) / 1000).toFixed(1)).join(', ')
    console.log(name.padEnd(26), String(s.times.length).padEnd(8), gaps.padEnd(26), s.delivered ? 'yes' : 'no')
}
process.exit(0)
