import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { CodeBlock } from '@/components/code-block'
import { Panel } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'

import type { FeatureFlag } from './api'
import { groupOf, type Kind, kindOf, variantsOf } from './model'
import { flagSnippets } from './snippets'

interface CodeForProps {
  flagKey: string
  kind: Kind
  /** Their keys. The code compares with the last one, or with `variant`. */
  variants: readonly string[]
  variant?: string | undefined
  hasPayload: boolean
  groupType: number | null
  persists: boolean
}

/** Ready code for each SDK, with a choice of language that stays while the page is open. */
export function CodeFor({ flagKey, kind, variants, variant, hasPayload, groupType, persists }: CodeForProps) {
  const { team } = useCurrentProject()
  const types = useGroupTypes(team.id)
  const snippets = flagSnippets({
    key: flagKey,
    kind,
    variant: variant ?? variants.at(-1) ?? 'test',
    hasPayload,
    group: groupType === null ? null : (types.data?.find((type) => type.group_type_index === groupType)?.group_type ?? 'group'),
    host: window.location.origin,
    token: team.api_token,
  })
  const [id, setId] = useState('')
  const snippet = snippets.find((item) => item.id === id) ?? snippets[0]
  if (!snippet) return null
  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center justify-between gap-2">
        <span className="font-medium">Ask for the flag</span>
        <Select
          inline
          aria-label="Language"
          options={snippets.map((item) => ({ value: item.id, label: item.label }))}
          value={snippet.id}
          onChange={setId}
        />
      </div>
      <CodeBlock code={snippet.code} label={`${snippet.label} code`} />
      {snippet.older && (
        <>
          <p className="text-muted">With a version before {snippet.older.before}:</p>
          <CodeBlock code={snippet.older.code} label={`${snippet.label} code for older versions`} />
        </>
      )}
      {snippet.local && (
        <div className="flex flex-col gap-3 border-t border-line pt-4">
          <div>
            <span className="font-medium">{kind === 'config' ? 'Server key' : 'Evaluate on your server'}</span>
            <p className="text-muted">
              {kind === 'config'
                ? 'Remote config is only given to servers with a server key.'
                : 'With a server key, the SDK loads the rules once in a while and answers without a request for each person.'}
            </p>
          </div>
          <CodeBlock code={snippet.local} label={`${snippet.label} setup`} />
          <p>
            Make a key under{' '}
            <Link className="text-accent underline" to="/project/$teamId/settings/server-keys" params={{ teamId: team.id }}>
              server keys
            </Link>{' '}
            and keep it out of web pages and apps.
            {persists && ' This flag keeps its result when somebody signs in, so SDKs still ask the server for it.'}
          </p>
        </div>
      )}
    </div>
  )
}

/** The code for a flag as it is saved. */
export function FlagCode({ flag, variant }: { flag: FeatureFlag; variant?: string }) {
  const { filters } = flag
  const [first] = filters?.groups ?? []
  const ofFlag = filters?.aggregation_group_type_index ?? null
  return (
    <Panel title="Implementation">
      <CodeFor
        flagKey={flag.key}
        kind={kindOf(flag)}
        variants={variantsOf(filters).map(({ key }) => key)}
        variant={variant}
        hasPayload={Object.keys(filters?.payloads ?? {}).length > 0}
        groupType={first ? groupOf(first, ofFlag) : ofFlag}
        persists={flag.ensure_experience_continuity}
      />
    </Panel>
  )
}
