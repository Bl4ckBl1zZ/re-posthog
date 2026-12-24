import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

import { ORDERS, SEVERITIES, STATUSES, type Order, type Severity, type Status } from './api'

/** What both the list and an issue look at. */
export interface RangeSearch {
  date_from?: string | undefined
  date_to?: string | undefined
  filters?: PropertyFilter[] | undefined
  /** One of the filters is enough. */
  any?: boolean | undefined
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
  /** Choices of quick filters. */
  quick?: string | undefined
  /** Ids of issues that are left out, with commas. */
  hide?: string | undefined
}

export interface InsightsSearch extends RangeSearch {
  /** Choices of quick filters. */
  quick?: string | undefined
}

export const EXCEPTION_TABS = ['stack', 'properties', 'timeline', 'recording'] as const
export type ExceptionTab = (typeof EXCEPTION_TABS)[number]

export interface IssueSearch extends RangeSearch {
  search?: string | undefined
  /** The exception that is open, and its time. */
  event?: string | undefined
  at?: string | undefined
  tab?: ExceptionTab | undefined
  /** Only exceptions of sessions with a recording. */
  recorded?: boolean | undefined
}

/** The parts of the configuration, in the order of their list. */
export const SECTIONS = [
  'general',
  'alerting',
  'spikes',
  'assignment_rules',
  'grouping_rules',
  'severity_rules',
  'tag_rules',
  'suppression_rules',
  'symbol_sets',
  'releases',
] as const
export type Section = (typeof SECTIONS)[number]

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.every((filter: unknown) => typeof filter === 'object' && filter !== null && 'key' in filter && 'type' in filter)

const rangeSearch = (search: Record<string, unknown>): RangeSearch => ({
  date_from: searchText(search.date_from),
  date_to: searchText(search.date_to),
  filters: searchJson(search.filters, isFilters),
  any: searchFlag(search.any),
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
    quick: searchText(search.quick),
    hide: searchText(search.hide),
  }),
  component: lazyRouteComponent(() => import('./issues-page'), 'IssuesPage'),
})

const issue = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/$issueId',
  validateSearch: (search: Record<string, unknown>): IssueSearch => ({
    ...rangeSearch(search),
    search: searchText(search.search),
    event: searchText(search.event),
    at: searchText(search.at),
    tab: searchOneOf(search.tab, EXCEPTION_TABS),
    recorded: searchFlag(search.recorded),
  }),
  component: lazyRouteComponent(() => import('./issue-page'), 'IssuePage'),
})

const insights = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/insights',
  validateSearch: (search: Record<string, unknown>): InsightsSearch => ({ ...rangeSearch(search), quick: searchText(search.quick) }),
  component: lazyRouteComponent(() => import('./insights-page'), 'InsightsPage'),
})

const configuration = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/configuration',
  validateSearch: (search: Record<string, unknown>): { section?: Section | undefined } => ({
    section: searchOneOf(search.section, SECTIONS),
  }),
  component: lazyRouteComponent(() => import('./configuration-page'), 'ConfigurationPage'),
})

/** Addresses of before, when rules and source maps had pages of their own. */
const rules = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/rules',
  validateSearch: (search: Record<string, unknown>): { kind?: Section | undefined } => ({ kind: searchOneOf(search.kind, SECTIONS) }),
  beforeLoad: ({ params, search }) => {
    throw redirect({
      to: '/project/$teamId/error_tracking/configuration',
      params,
      search: { section: search.kind ?? 'grouping_rules' },
      replace: true,
    })
  },
})

const sourceMaps = createRoute({
  getParentRoute: () => projectRoute,
  path: 'error_tracking/source-maps',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/error_tracking/configuration', params, search: { section: 'symbol_sets' }, replace: true })
  },
})

export const routes = [list, insights, configuration, rules, sourceMaps, issue] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    errors: typeof routes
  }
}
