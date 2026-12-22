export interface Snippet {
  id: string
  label: string
  /** Steps with code, in order. */
  steps: { title: string; code: string }[]
}

/** Quotes text for a place inside code. JSON strings are valid in JavaScript, Python and Rust. */
const quote = (text: string) => JSON.stringify(text)

/**
 * How to send events to this server. PostHog's own SDKs work, because the server speaks
 * their protocol. Only the host differs.
 */
export function snippets(host: string, token: string): Snippet[] {
  const [h, t] = [quote(host), quote(token)]
  return [
    {
      id: 'html',
      label: 'Web page',
      steps: [
        {
          title: 'Add this inside <head> on every page',
          code: `<script>
  window.posthog = window.posthog || []
  posthog.people = []
  posthog._i = [[${t}, { api_host: ${h}, defaults: '2026-08-30' }, 'posthog']]
</script>
<script async src=${quote(`${host}/static/array.js`)}></script>`,
        },
        {
          title: 'Send your own event',
          code: `posthog.push(['capture', 'signed up', { plan: 'team' }])`,
        },
      ],
    },
    {
      id: 'js',
      label: 'JavaScript',
      steps: [
        { title: 'Install the package', code: 'npm install posthog-js' },
        {
          title: 'Start it once, when your app loads',
          code: `import posthog from 'posthog-js'

posthog.init(${t}, {
  api_host: ${h},
  defaults: '2026-08-30',
})`,
        },
        { title: 'Send your own event', code: `posthog.capture('signed up', { plan: 'team' })` },
      ],
    },
    {
      id: 'node',
      label: 'Node.js',
      steps: [
        { title: 'Install the package', code: 'npm install posthog-node' },
        {
          title: 'Send an event',
          code: `import { PostHog } from 'posthog-node'

const posthog = new PostHog(${t}, { host: ${h} })

posthog.capture({
  distinctId: 'user-123',
  event: 'signed up',
  properties: { plan: 'team' },
})

// Before the process ends: send what is still waiting.
await posthog.shutdown()`,
        },
      ],
    },
    {
      id: 'python',
      label: 'Python',
      steps: [
        { title: 'Install the package', code: 'pip install posthog' },
        {
          title: 'Send an event',
          code: `from posthog import Posthog

posthog = Posthog(${t}, host=${h})

posthog.capture("signed up", distinct_id="user-123", properties={"plan": "team"})

# Before the process ends: send what is still waiting.
posthog.shutdown()`,
        },
      ],
    },
    {
      id: 'http',
      label: 'HTTP',
      steps: [
        {
          title: 'Send an event without an SDK',
          code: `curl ${h}/i/v0/e/ \\
  -H 'Content-Type: application/json' \\
  -d '{
    "api_key": ${t},
    "event": "signed up",
    "distinct_id": "user-123",
    "properties": { "plan": "team" }
  }'`,
        },
      ],
    },
  ]
}
