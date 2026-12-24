import { getRouteApi } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { isComplete } from '@/components/property-filter'
import type { Sort } from '@/components/table'
import { useListMemory } from '@/lib/list-memory'

import type { ListFilters } from './api'
import type { ListSearch, View } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/ai')

/** Lists start with what has just happened, numbers over time with a week. */
export const usualFrom = (view: View) => (view === 'overview' || view === 'feedback' ? '-7d' : '-1h')

/** Columns of each list that the server can sort by. The first is the usual one. */
export const SORTS = {
  traces: ['started', 'cost', 'latency', 'tokens'],
  generations: ['time', 'cost', 'latency', 'tokens', 'model'],
  users: ['cost', 'traces', 'generations', 'errors', 'first_seen', 'last_seen'],
  errors: ['count', 'traces', 'generations', 'spans', 'embeddings', 'sessions', 'users', 'days', 'first_seen', 'last_seen'],
  tools: ['calls', 'results', 'failures', 'traces', 'users', 'sessions', 'alone', 'days', 'first_seen', 'last_seen'],
} as const satisfies Partial<Record<View, readonly string[]>>

export type Change = (next: Partial<ListSearch>) => void

export interface AiState {
  teamId: number
  timezone: string
  view: View
  search: ListSearch
  change: Change
  /** What all lists ask for. */
  filters: ListFilters
  withoutTests: boolean
  setWithoutTests: (on: boolean) => void
  sort: Sort | undefined
  /** With the order. */
  sorted: ListFilters
  onSort: (sort: Sort) => void
}

/** The AI page is in its address: tab, time, filters, order and what is open. */
export function useAi(): AiState {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const change: Change = (next) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  useListMemory<ListSearch>({
    key: 'ai',
    search,
    navigate: (kept) => void navigate({ search: kept, replace: true }),
    keep: ['view', 'from', 'to', 'without_tests', 'filters', 'search'],
  })
  const view = search.view ?? 'overview'
  const usual = team.test_account_filters_default_checked
  const withoutTests = search.without_tests ?? usual
  const complete = (search.filters ?? []).filter(isComplete)
  const filters: ListFilters = {
    date_from: search.from ?? usualFrom(view),
    date_to: search.to ?? null,
    model: search.model,
    user: search.user,
    error: search.error,
    tool: search.tool,
    ...(complete.length > 0 && { properties: JSON.stringify(complete) }),
    ...(withoutTests && { filter_test_accounts: true }),
    ...(search.errors && { errors: true }),
  }
  const columns: readonly string[] = view in SORTS ? SORTS[view as keyof typeof SORTS] : []
  const column = columns.includes(search.sort ?? '') ? search.sort : columns[0]
  const sort = column === undefined ? undefined : { column, descending: search.asc !== true }
  return {
    teamId: team.id,
    timezone: team.timezone,
    view,
    search,
    change,
    filters,
    withoutTests,
    setWithoutTests: (on) => change({ without_tests: on === usual ? undefined : on }),
    sort,
    sorted: { ...filters, sort: column, ...(search.asc && { ascending: true }) },
    // Of numbers and times, people want the largest first.
    onSort: (next) => {
      const isNew = next.column !== column
      change({ sort: next.column === columns[0] ? undefined : next.column, asc: !isNew && !next.descending ? true : undefined })
    },
  }
}
