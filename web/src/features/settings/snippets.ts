export interface Snippet {
  id: string
  label: string
  /** Steps with code, in order. */
  steps: { title: string; code: string }[]
}

/** Quotes text for a place inside code. JSON strings are valid in JavaScript, Python and Rust. */
const quote = (text: string) => JSON.stringify(text)

/** What pages call most. A call before the script has loaded waits in a list, as in PostHog's own snippet. */
const WEB_METHODS = [
  'capture identify alias group reset register register_once unregister set_config setPersonProperties',
  'setPersonPropertiesForFlags setGroupPropertiesForFlags resetGroups resetGroupPropertiesForFlags',
  'isFeatureEnabled getFeatureFlag getFeatureFlagPayload getFeatureFlagResult reloadFeatureFlags onFeatureFlags',
  'updateEarlyAccessFeatureEnrollment getEarlyAccessFeatures onSessionId captureException',
  'startSessionRecording stopSessionRecording startExceptionAutocapture stopExceptionAutocapture',
  'opt_in_capturing opt_out_capturing has_opted_in_capturing has_opted_out_capturing clear_opt_in_out_capturing',
  'get_distinct_id get_session_id get_property getSessionProperty createPersonProfile debug',
  'people.set people.set_once people.unset',
]

const WEB_STUBS = `  !function (d, p) {
    if (p.__SV) return
    window.posthog = p
    p._i = []
    p.people = []
    p.init = function (token, options, name) {
      ;(
${WEB_METHODS.map((line, index) => `        '${line}${index < WEB_METHODS.length - 1 ? " ' +" : "'"}`).join('\n')}
      ).split(' ').forEach(function (method) {
        var path = method.split('.')
        var target = path[1] ? p.people : p
        var key = path.pop()
        target[key] = function () {
          target.push([key].concat([].slice.call(arguments)))
        }
      })
      var s = d.createElement('script')
      s.async = true
      s.crossOrigin = 'anonymous'
      s.src = options.api_host + '/static/array.js'
      var first = d.getElementsByTagName('script')[0]
      first.parentNode.insertBefore(s, first)
      p._i.push([token, options, name || 'posthog'])
    }
    p.__SV = 1
  }(document, window.posthog || [])`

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
${WEB_STUBS}
  posthog.init(${t}, { api_host: ${h}, defaults: '2026-08-30' })
</script>`,
        },
        {
          title: 'Send your own event',
          code: `posthog.capture('signed up', { plan: 'team' })`,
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
