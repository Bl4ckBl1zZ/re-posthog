import { useState } from 'react'

import type { QueryNode } from '@/api/query'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeEditor } from '@/components/code-editor'

const write = (query: QueryNode) => JSON.stringify(query, null, 2)

/** The query in a text, or what is wrong with it. */
export function readSource(text: string): QueryNode | string {
  try {
    const value: unknown = JSON.parse(text)
    if (typeof value !== 'object' || value === null || Array.isArray(value)) return 'This is not an object.'
    if (!('kind' in value) || typeof value.kind !== 'string') return 'It needs a "kind", such as "TrendsQuery".'
    return value as QueryNode
  } catch (error) {
    return error instanceof Error ? error.message : 'This is not JSON.'
  }
}

/** The insight as it is stored, to change anything in it. Changes count with "Update". */
export function SourceEditor({ query, onChange }: { query: QueryNode; onChange: (query: QueryNode) => void }) {
  const current = write(query)
  const [draft, setDraft] = useState<{ from: string; text: string }>({ from: current, text: current })
  // Something else on the page has changed the insight.
  if (draft.from !== current) setDraft({ from: current, text: current })
  const [problem, setProblem] = useState<string | null>(null)
  const apply = () => {
    const next = readSource(draft.text)
    setProblem(typeof next === 'string' ? next : null)
    if (typeof next !== 'string') onChange(next)
  }
  return (
    <section aria-label="Source" className="flex flex-col gap-2 rounded-lg border border-line bg-surface p-3">
      <CodeEditor label="Source of the insight" value={draft.text} onChange={(text) => setDraft({ from: current, text })} onSubmit={apply} height="24rem" />
      {problem && <Banner tone="danger">{problem}</Banner>}
      <div>
        <Button variant="primary" size="sm" disabled={draft.text === current} onClick={apply}>
          Update
        </Button>
      </div>
    </section>
  )
}
