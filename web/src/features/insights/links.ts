import type { QueryNode } from '@/api/query'
import { stringifySearch } from '@/lib/search'

import { sourceOf } from './query'

export interface NewInsightOptions {
  /** Save puts the insight on this dashboard and goes back to it. */
  dashboard?: number | undefined
  /** What the insight is called until somebody changes it. */
  name?: string | undefined
}

/**
 * Address of the editor for a new insight with this query. SQL opens in the SQL editor. Go there with
 * `navigate({ href })`, or show it as a link.
 */
export function newInsightLink(teamId: number, query: object, { dashboard, name }: NewInsightOptions = {}): string {
  const node = query as QueryNode
  const source = sourceOf(node)
  if (source.kind === 'HogQLQuery') {
    const q = typeof source.query === 'string' ? source.query : ''
    return `/project/${teamId}/sql${stringifySearch({ q, dashboard, name })}`
  }
  return `/project/${teamId}/insights/new${stringifySearch({ q: source, dashboard, name })}`
}
