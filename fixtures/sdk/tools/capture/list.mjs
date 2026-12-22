// Usage: node list.mjs <raw.jsonl>... : one line per distinct request, for a quick look at a recording.
import fs from 'node:fs'
const c = {}
for (const f of process.argv.slice(2)) for (const l of fs.readFileSync(f, 'utf8').trim().split('\n')) {
    const r = JSON.parse(l)
    const q = r.query.filter(([k]) => !['_', 'ip', 'ver'].includes(k)).map((x) => x.join('=')).join('&')
    const k = `${r.scenario} ${r.method} ${r.path}${q ? '?' + q : ''} [${r.headers['content-type'] ?? ''}|${r.headers['content-encoding'] ?? ''}] ${r.response.status}`
    c[k] = (c[k] || 0) + 1
}
console.log(Object.entries(c).sort(([a], [b]) => (a < b ? -1 : 1)).map(([k, v]) => `${v}x ${k}`).join('\n'))
