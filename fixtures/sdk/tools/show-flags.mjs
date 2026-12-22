// Usage: node show-flags.mjs : every flag fixture on one line.
import fs from 'node:fs'
const read = (dir) => fs.readdirSync(new URL(`../flags/${dir}/`, import.meta.url)).map((f) => JSON.parse(fs.readFileSync(new URL(`../flags/${dir}/${f}`, import.meta.url))))
const groups = {}
for (const { input: i, expected: e } of read('match')) {
    const key = `${i.filter.operator ?? 'default'} ${JSON.stringify(i.filter.value)}${i.null_counts_as_not_set ? ' (null counts as not set)' : ''}${i.timezone === 'UTC' ? '' : ' ' + i.timezone}`
    ;(groups[key] ??= []).push(`${'p' in i.properties ? JSON.stringify(i.properties.p) : 'MISSING'}=${'match' in e ? e.match : e.error ?? 'PARSE ERROR ' + e.parse_error}`)
}
for (const [k, v] of Object.entries(groups)) console.log(`${k} :: ${v.join('  ')}`)
console.log('')
for (const { name, expected: e } of read('evaluate')) {
    const line = !e.v2 ? JSON.stringify(e) : (e.v2.errorsWhileComputingFlags ? 'ERRORS ' : '') + Object.values(e.v2.flags).map((f) =>
        `${f.key}=${f.variant ?? f.enabled}${f.failed ? ' FAILED' : ''} ${f.reason.code}/${f.reason.condition_index} "${f.reason.description}"${f.metadata.payload == null ? '' : ' payload=' + JSON.stringify(f.metadata.payload)}`).join(' | ')
    console.log(`${name}: ${line}`)
}
