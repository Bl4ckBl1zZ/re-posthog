// A backend that has much to send after an outage. Arguments: host, token, rounds, events in each.
import { createRequire } from 'node:module'
import { join } from 'node:path'

const { PostHog } = createRequire(join(process.cwd(), 'tests/sdk/x.js'))('posthog-node')
const [host, token, rounds, size] = process.argv.slice(2)
const client = new PostHog(token, { host })
let errors = 0
client.on('error', () => errors++)
for (let round = 0; round < Number(rounds); round++) {
  // Its queue has 10,000 places.
  for (let n = 0; n < Number(size); n++) {
    client.capture({ distinctId: `user-${n % 500}`, event: 'catch up node', properties: { round, n, text: 'x'.repeat(500) } })
  }
  await client.flush().catch(() => errors++)
}
await client.shutdown(60_000).catch(() => errors++)
console.log(JSON.stringify({ errors }))
