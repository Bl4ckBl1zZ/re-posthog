// Usage: node show.mjs <endpoint folder> [name prefix] : one line per fixture with its expected answer.
import fs from 'node:fs'
const [dir, prefix = ''] = process.argv.slice(2)
const root = new URL(`../http/${dir}/`, import.meta.url)
for (const f of fs.readdirSync(root).filter((f) => f.startsWith(prefix))) {
    const c = JSON.parse(fs.readFileSync(new URL(f, root)))
    const events = (c.expected_events ?? []).map(({ data_type, headers, event: e }) => {
        const d = e.data ?? {}
        return `${data_type}${headers && Object.keys(headers).length ? JSON.stringify(headers) : ''} id=${JSON.stringify(e.distinct_id)?.slice(0, 40)} ts=${e.timestamp ?? d.timestamp} ip=${e.ip} ev=${d.event ?? e.event}`
    })
    console.log(`${f.slice(0, -5)}: ${c.expected.status} ${(c.expected.body ?? '').slice(0, 170)}${events.length ? '\n     ' + events.join('\n     ') : ''}`)
}
