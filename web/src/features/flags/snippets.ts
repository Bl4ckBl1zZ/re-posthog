import type { Kind } from './model'

export interface FlagSnippet {
  id: string
  label: string
  /** Evaluates flags itself when it has a server key. */
  isServer: boolean
  code: string
  /** The same for versions before the call in `code`. */
  older?: { before: string; code: string }
  /** How it gets the rules, to evaluate flags without a request for each. */
  local?: string
}

interface About {
  key: string
  kind: Kind
  /** A variant to compare with. */
  variant: string
  hasPayload: boolean
  /** Type of the group that the flag is for, such as `company`. */
  group: string | null
  host: string
  token: string
}

/** Quotes text for a place inside code. JSON strings are valid in all of these languages. */
const quote = (text: string) => JSON.stringify(text)
const lines = (...parts: (string | false)[]) => parts.filter((part) => part !== false).join('\n')

export function flagSnippets({ key, kind, variant, hasPayload, group, host, token }: About): FlagSnippet[] {
  const [k, v, h, t] = [quote(key), quote(variant), quote(host), quote(token)]
  if (kind === 'config') return configSnippets(k, h, t)
  const many = kind === 'variants'
  const g = group === null ? null : quote(group)
  return [
    {
      id: 'web',
      label: 'JavaScript',
      isServer: false,
      code: lines(
        g !== null && `posthog.group(${g}, 'id of the group')\n`,
        `posthog.onFeatureFlags(() => {`,
        many
          ? `  if (posthog.getFeatureFlag(${k}) === ${v}) {`
          : `  if (posthog.isFeatureEnabled(${k})) {`,
        `    // Show the feature`,
        `  }`,
        hasPayload && `  const payload = posthog.getFeatureFlagResult(${k})?.payload`,
        `})`,
      ),
    },
    {
      id: 'react',
      label: 'React',
      isServer: false,
      code: lines(
        `import { ${many ? 'useFeatureFlagVariantKey' : 'useFeatureFlagEnabled'}${hasPayload ? ', useFeatureFlagPayload' : ''} } from '@posthog/react'`,
        '',
        `function Feature() {`,
        many
          ? `  const variant = useFeatureFlagVariantKey(${k})`
          : `  const isEnabled = useFeatureFlagEnabled(${k})`,
        hasPayload && `  const payload = useFeatureFlagPayload(${k})`,
        many ? `  return variant === ${v} ? <New /> : <Old />` : `  return isEnabled ? <New /> : <Old />`,
        `}`,
      ),
    },
    {
      id: 'node',
      label: 'Node.js',
      isServer: true,
      code: lines(
        `const flags = await posthog.evaluateFlags('distinct id'${g === null ? '' : `, { groups: { ${g}: 'id of the group' } }`})`,
        `if (${many ? `flags.getFlag(${k}) === ${v}` : `flags.isEnabled(${k})`}) {`,
        `  // Show the feature`,
        `}`,
        hasPayload && `const payload = flags.getFlagPayload(${k})`,
      ),
      older: {
        before: '5.33.0',
        code: lines(
          `const ${many ? 'variant' : 'isEnabled'} = await posthog.${many ? 'getFeatureFlag' : 'isFeatureEnabled'}(${k}, 'distinct id'${g === null ? '' : `, {`}`,
          g !== null && `  groups: { ${g}: 'id of the group' },\n}`,
        ).trimEnd() + ')' + (hasPayload ? `\nconst payload = await posthog.getFeatureFlagPayload(${k}, 'distinct id')` : ''),
      },
      local: lines(
        `import { PostHog } from 'posthog-node'`,
        '',
        `const posthog = new PostHog(${t}, {`,
        `  host: ${h},`,
        `  personalApiKey: process.env.POSTHOG_SERVER_KEY,`,
        `})`,
      ),
    },
    {
      id: 'python',
      label: 'Python',
      isServer: true,
      code: lines(
        `flags = posthog.evaluate_flags("distinct id"${g === null ? '' : `, groups={${g}: "id of the group"}`})`,
        `if ${many ? `flags.get_flag(${k}) == ${v}` : `flags.is_enabled(${k})`}:`,
        `    pass  # Show the feature`,
        hasPayload && `payload = flags.get_flag_payload(${k})`,
      ),
      older: {
        before: '7.14.0',
        code: lines(
          `${many ? 'variant' : 'is_enabled'} = posthog.${many ? 'get_feature_flag' : 'feature_enabled'}(${k}, "distinct id"${g === null ? '' : `, groups={${g}: "id of the group"}`})`,
          hasPayload && `payload = posthog.get_feature_flag_payload(${k}, "distinct id")`,
        ),
      },
      local: lines(
        `import os`,
        `from posthog import Posthog`,
        '',
        `posthog = Posthog(`,
        `    ${t},`,
        `    host=${h},`,
        `    personal_api_key=os.environ["POSTHOG_SERVER_KEY"],`,
        `)`,
      ),
    },
    {
      id: 'php',
      label: 'PHP',
      isServer: true,
      code: lines(
        `$flags = PostHog::evaluateFlags('distinct id'${group === null ? '' : `, ['${group}' => 'id of the group']`});`,
        `if (${many ? `$flags->getFlag('${key}') === '${variant}'` : `$flags->isEnabled('${key}')`}) {`,
        `    // Show the feature`,
        `}`,
        hasPayload && `$payload = $flags->getFlagPayload('${key}');`,
      ),
      older: {
        before: '4.3.0',
        code: `$result = PostHog::${many ? 'getFeatureFlag' : 'isFeatureEnabled'}('${key}', 'distinct id'${group === null ? '' : `, ['${group}' => 'id of the group']`});`,
      },
      local: `PostHog::init(${t}, ['host' => ${h}], null, getenv('POSTHOG_SERVER_KEY'));`,
    },
    {
      id: 'ruby',
      label: 'Ruby',
      isServer: true,
      code: lines(
        `flags = posthog.evaluate_flags("distinct id"${g === null ? '' : `, groups: { ${g} => "id of the group" }`})`,
        `if ${many ? `flags.get_flag(${k}) == ${v}` : `flags.enabled?(${k})`}`,
        `  # Show the feature`,
        `end`,
        hasPayload && `payload = flags.get_flag_payload(${k})`,
      ),
      older: {
        before: '3.7.0',
        code: `result = posthog.${many ? 'get_feature_flag' : 'is_feature_enabled'}(${k}, "distinct id"${g === null ? '' : `, groups: { ${g} => "id of the group" }`})`,
      },
      local: lines(
        `posthog = PostHog::Client.new(`,
        `  api_key: ${t},`,
        `  host: ${h},`,
        `  personal_api_key: ENV["POSTHOG_SERVER_KEY"]`,
        `)`,
      ),
    },
    {
      id: 'go',
      label: 'Go',
      isServer: true,
      code: lines(
        `flags, err := client.EvaluateFlags(posthog.EvaluateFlagsPayload{`,
        `    DistinctId: "distinct id",`,
        g !== null && `    Groups:     posthog.NewGroups().Set(${g}, "id of the group"),`,
        `})`,
        `if err == nil && ${many ? `flags.GetFlag(${k}) == ${v}` : `flags.IsEnabled(${k})`} {`,
        `    // Show the feature`,
        `}`,
        hasPayload && `payload := flags.GetFlagPayload(${k})`,
      ),
      older: {
        before: '1.12.5',
        code: lines(
          `result, err := client.${many ? 'GetFeatureFlag' : 'IsFeatureEnabled'}(posthog.FeatureFlagPayload{`,
          `    Key:        ${k},`,
          `    DistinctId: "distinct id",`,
          g !== null && `    Groups:     posthog.NewGroups().Set(${g}, "id of the group"),`,
          `})`,
        ),
      },
      local: lines(
        `client, err := posthog.NewWithConfig(${t}, posthog.Config{`,
        `    Endpoint:       ${h},`,
        `    PersonalApiKey: os.Getenv("POSTHOG_SERVER_KEY"),`,
        `})`,
      ),
    },
    {
      id: 'ios',
      label: 'iOS',
      isServer: false,
      code: many
        ? `if PostHogSDK.shared.getFeatureFlag(${k}) as? String == ${v} {\n    // Show the feature\n}`
        : `if PostHogSDK.shared.isFeatureEnabled(${k}) {\n    // Show the feature\n}`,
    },
    {
      id: 'android',
      label: 'Android',
      isServer: false,
      code: many
        ? `if (PostHog.getFeatureFlag(${k}) == ${v}) {\n    // Show the feature\n}`
        : `if (PostHog.isFeatureEnabled(${k})) {\n    // Show the feature\n}`,
    },
    {
      id: 'http',
      label: 'HTTP',
      isServer: false,
      code: lines(
        `curl '${host}/flags/?v=2' \\`,
        `  -H 'Content-Type: application/json' \\`,
        `  -d '${JSON.stringify({ token, distinct_id: 'distinct id', ...(group !== null && { groups: { [group]: 'id of the group' } }) })}'`,
      ),
    },
  ]
}

function configSnippets(k: string, h: string, t: string): FlagSnippet[] {
  return [
    {
      id: 'node',
      label: 'Node.js',
      isServer: true,
      code: `const config = await posthog.getRemoteConfigPayload(${k})`,
      local: `import { PostHog } from 'posthog-node'\n\nconst posthog = new PostHog(${t}, {\n  host: ${h},\n  personalApiKey: process.env.POSTHOG_SERVER_KEY,\n})`,
    },
    {
      id: 'python',
      label: 'Python',
      isServer: true,
      code: `config = posthog.get_remote_config_payload(${k})`,
      local: `import os\nfrom posthog import Posthog\n\nposthog = Posthog(\n    ${t},\n    host=${h},\n    personal_api_key=os.environ["POSTHOG_SERVER_KEY"],\n)`,
    },
  ]
}
