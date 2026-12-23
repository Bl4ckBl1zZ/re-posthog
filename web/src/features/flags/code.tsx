import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { CodeBlock } from '@/components/code-block'
import { Panel } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'

import type { FeatureFlag } from './api'
import { kindOf, variantsOf } from './model'
import { flagSnippets } from './snippets'

export function FlagCode({ flag }: { flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  const types = useGroupTypes(team.id)
  const index = flag.filters?.aggregation_group_type_index ?? null
  const variants = variantsOf(flag.filters)
  const snippets = flagSnippets({
    key: flag.key,
    kind: kindOf(flag),
    variant: variants.at(-1)?.key ?? 'test',
    hasPayload: Object.keys(flag.filters?.payloads ?? {}).length > 0,
    group: index === null ? null : (types.data?.find((type) => type.group_type_index === index)?.group_type ?? 'group'),
    host: window.location.origin,
    token: team.api_token,
  })
  const [id, setId] = useState('')
  const snippet = snippets.find((item) => item.id === id) ?? snippets[0]
  if (!snippet) return null
  return (
    <div className="flex flex-col gap-5">
      <Panel
        title="Ask for the flag"
        actions={
          <Select
            inline
            aria-label="Language"
            options={snippets.map((item) => ({ value: item.id, label: item.label }))}
            value={snippet.id}
            onChange={setId}
          />
        }
      >
        <div className="flex flex-col gap-3">
          <CodeBlock code={snippet.code} label={`${snippet.label} code`} />
          {snippet.older && (
            <>
              <p className="text-muted">With a version before {snippet.older.before}:</p>
              <CodeBlock code={snippet.older.code} label={`${snippet.label} code for older versions`} />
            </>
          )}
        </div>
      </Panel>
      {snippet.local && (
        <Panel
          title={flag.is_remote_configuration ? 'Server key' : 'Evaluate on your server'}
          description={
            flag.is_remote_configuration
              ? 'Remote config is only given to servers with a server key.'
              : 'With a server key, the SDK loads the rules once in a while and answers without a request for each person.'
          }
        >
          <div className="flex flex-col gap-3">
            <CodeBlock code={snippet.local} label={`${snippet.label} setup`} />
            <p>
              Make a key under{' '}
              <Link className="text-accent underline" to="/project/$teamId/settings/server-keys" params={{ teamId: team.id }}>
                server keys
              </Link>{' '}
              and keep it out of web pages and apps.
              {flag.ensure_experience_continuity &&
                ' This flag keeps its result when somebody signs in, so SDKs still ask the server for it.'}
            </p>
          </div>
        </Panel>
      )}
    </div>
  )
}
