import type { QueryNode } from '@/api/query'

import { fail, type MockFeature } from './mock'
import { mockState } from './state'
import type { World } from './world'

export interface MockAnswer {
  results: unknown
  columns?: string[]
  types?: [string, string][]
  hasMore?: boolean
}

type Awaitable<T> = T | Promise<T>
type Answer = (query: QueryNode, teamId: number) => Awaitable<MockAnswer | undefined>

export const queryAnswers = mockState(
  (): { kinds: Record<string, Answer>; features: Map<string, Record<string, Answer>>; kept: Map<string, object>; waits: string | null } => ({
    /** For tests: comes before those of the features. */
    kinds: {},
    features: new Map(),
    /** What the server keeps, by team and query. */
    kept: new Map(),
    waits: null,
  }),
)

/**
 * Adds the answers of a feature, by kind of query. Its `mock.ts` calls this:
 *
 *     answerQueries(world, 'insights', { TrendsQuery: (query) => ({ results: [...] }) })
 *
 * Several features can answer the same kind, each only its own queries: return `undefined` for the
 * others. When two answer the same query, the request fails and says which.
 */
export function answerQueries(world: World, feature: string, answers: Record<string, Answer>) {
  queryAnswers(world).features.set(feature, answers)
}

async function findAnswer(world: World, query: QueryNode, teamId: number): Promise<MockAnswer> {
  const { kinds, features } = queryAnswers(world)
  const own = await kinds[query.kind]?.(query, teamId)
  if (own) return own
  const found: [string, MockAnswer][] = []
  for (const [feature, answers] of features) {
    const answer = await answers[query.kind]?.(query, teamId)
    if (answer) found.push([feature, answer])
  }
  const [first] = found
  if (!first) throw fail(400, 'invalid_input', `${query.kind} is not supported.`, 'query')
  if (found.length > 1) {
    const names = found.map(([feature]) => feature).join(' and ')
    throw fail(500, 'two_mocks', `The mocks of ${names} both answer this ${query.kind}.`)
  }
  return first[1]
}

export const queries: MockFeature = (world) => ({
  'GET /api/environments/:team/query/:name/turn/': () => ({ waits: queryAnswers(world).waits }),
  'POST /api/environments/:team/query/': async ({ params, body }) => {
    const { kept } = queryAnswers(world)
    const { query, refresh, ...overrides } = body as { query?: QueryNode; refresh?: unknown }
    if (!query?.kind) throw fail(400, 'invalid_input', 'The query has no `kind`.', 'query')
    const key = JSON.stringify([params.team, query, overrides])
    const before = kept.get(key)
    if (before && !String(refresh).includes('force')) return { ...before, is_cached: true }
    const { columns = null, types = null, hasMore = false, results } = await findAnswer(world, query, Number(params.team))
    const fresh = { results, columns, types, hasMore, last_refresh: new Date().toISOString(), timezone: 'Europe/Berlin' }
    kept.set(key, fresh)
    return { ...fresh, is_cached: false }
  },
})
