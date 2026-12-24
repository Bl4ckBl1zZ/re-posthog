import { isComplete, type PropertyFilter } from '@/components/property-filter'
import { FilterBar } from '@/components/filter-bar'

import type { Scope } from './api'

export interface ScopeSearch {
  date_from?: string | undefined
  date_to?: string | undefined
  filters?: PropertyFilter[] | undefined
  /** One of the filters is enough. */
  any?: boolean | undefined
  external?: boolean | undefined
}

export const DEFAULT_FROM = '-7d'

export const rangeOf = (search: ScopeSearch) => ({
  date_from: search.date_from ?? DEFAULT_FROM,
  date_to: search.date_to ?? null,
})

/** `more` are filters that always have to fit, such as quick filters. */
export function scopeOf(search: ScopeSearch, more: readonly PropertyFilter[] = []): Scope {
  const own = (search.filters ?? []).filter(isComplete)
  const isAny = search.any === true && own.length > 1
  return {
    date_range: rangeOf(search),
    filters: !isAny ? [...own, ...more] : more.length === 0 ? { type: 'OR', values: own } : joined(own, more),
    filter_test_accounts: search.external ?? false,
  }
}

/** One group inside of the other: the server takes this, but no page edits it. */
const joined = (any: readonly PropertyFilter[], all: readonly PropertyFilter[]) =>
  ({ type: 'AND', values: [{ type: 'OR', values: any }, { type: 'AND', values: all }] }) as unknown as Scope['filters']

interface ScopeFiltersProps {
  search: ScopeSearch
  onChange: (change: ScopeSearch) => void
}

/** The filters of both the list and one issue, as chips. */
export function ScopeFilters({ search, onChange }: ScopeFiltersProps) {
  return (
    <FilterBar
      groups={['event_properties', 'person_properties', 'session_properties', 'feature_flags', 'cohorts', 'sql']}
      eventNames={['$exception']}
      filters={search.filters ?? []}
      onChange={(filters) => onChange({ filters: filters.length > 0 ? filters : undefined })}
      match={search.any ? 'OR' : 'AND'}
      onMatch={(match) => onChange({ any: match === 'OR' || undefined })}
    />
  )
}
