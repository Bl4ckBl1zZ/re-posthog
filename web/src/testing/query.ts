import type { QueryNode } from '@/api/query'

import { fail, type MockFeature } from './mock'
import { mockState } from './state'

export interface MockAnswer {
  results: unknown
  columns?: string[]
  types?: [string, string][]
  hasMore?: boolean
}

type Answer = (query: QueryNode, teamId: number) => MockAnswer | Promise<MockAnswer>

/**
 * Answers of the fake server for each kind of query. The `mock.ts` of a feature adds its own:
 *
 *     queryAnswers(world).kinds.TrendsQuery = (query) => ({ results: [...] })
 */
export const queryAnswers = mockState((): { kinds: Record<string, Answer>; kept: Map<string, object> } => ({
  kinds: {},
  /** What the server keeps, by team and query. */
  kept: new Map(),
}))

export const queries: MockFeature = (world) => ({
  'POST /api/environments/:team/query/': async ({ params, body }) => {
    const { kinds, kept } = queryAnswers(world)
    const { query, refresh, ...overrides } = body as { query?: QueryNode; refresh?: unknown }
    if (!query?.kind) throw fail(400, 'invalid_input', 'The query has no `kind`.', 'query')
    const answer = kinds[query.kind]
    if (!answer) throw fail(400, 'invalid_input', `${query.kind} is not supported.`, 'query')
    const key = JSON.stringify([params.team, query, overrides])
    const before = kept.get(key)
    if (before && !String(refresh).includes('force')) return { ...before, is_cached: true }
    const { columns = null, types = null, hasMore = false, results } = await answer(query, Number(params.team))
    const fresh = { results, columns, types, hasMore, last_refresh: new Date().toISOString(), timezone: 'Europe/Berlin' }
    kept.set(key, fresh)
    return { ...fresh, is_cached: false }
  },
})
