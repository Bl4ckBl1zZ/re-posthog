import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

import { ORDERS, RULE_KINDS, SEVERITIES, STATUSES, type Order, type RuleKind, type Severity, type Status } from './api'

/** What both the list and an issue look at. */
interface RangeSearch {
  date_from?: string | undefined
  date_to?: string | undefined
  filters?: PropertyFilter[] | undefined
  /** Leaves out people of the own team. */
  external?: boolean | undefined
}

export interface ListSearch extends RangeSearch {
  /** `all` for every status. */
  status?: Status | 'all' | undefined
  severity?: Severity | undefined
  tag?: string | undefined
  assignee?: string | undefined
  search?: string | undefined
  order?: Order | undefined
  ascending?: boolean | undefined
}

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.every((filter: unknown) => typeof filter === 'object' && filter !== null && 'key' in filter && 'type' in filter)

const rangeSearch = (search: Record<string, unknown>): RangeSearch => ({
  date_from: searchText(search.date_from),
  date_to: searchText(search.date_to),
  filters: searchJson(search.filters, isFilters),
  external: searchFlag(search.external),
})

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    ...rangeSearch(search),
    status: searchOneOf(search.status, [...STATUSES, 'all']),
    severity: searchOneOf(search.severity, SEVERITIES),
    tag: searchText(search.tag),
    assignee: searchText(search.assignee),
    search: searchText(search.search),
    order: searchOneOf(search.order, ORDERS),
    ascending: searchFlag(search.ascending),
  }),
  component: lazyRouteComponent(() => import('./issues-page'), 'IssuesPage'),
})

const issue = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/$issueId',
  validateSearch: (search: Record<string, unknown>): RangeSearch => rangeSearch(search),
  component: lazyRouteComponent(() => import('./issue-page'), 'IssuePage'),
})

const rules = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/rules',
  validateSearch: (search: Record<string, unknown>): { kind?: RuleKind | 'spikes' | undefined } => ({
    kind: searchOneOf(search.kind, [...RULE_KINDS, 'spikes']),
  }),
  component: lazyRouteComponent(() => import('./rules-page'), 'RulesPage'),
})

const symbols = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/source-maps',
  validateSearch: (search: Record<string, unknown>): { search?: string | undefined } => ({
    search: searchText(search.search),
  }),
  component: lazyRouteComponent(() => import('./symbols-page'), 'SymbolsPage'),
})

export const routes = [list, rules, symbols, issue] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    errors: typeof routes
  }
}
