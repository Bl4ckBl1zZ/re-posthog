import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchJson, searchNumber, searchOneOf, searchText } from '@/lib/search'

import type { Status } from './api'

export const STATUSES = ['draft', 'running', 'paused', 'exposure_frozen', 'stopped'] as const satisfies readonly Status[]
export const LIST_TABS = ['experiments', 'shared-metrics', 'holdouts', 'history', 'settings'] as const
export const ORDERS = [
  'name',
  '-name',
  'created_by',
  '-created_by',
  'created_at',
  '-created_at',
  'start_date',
  '-start_date',
  'duration',
  '-duration',
  'status',
  '-status',
  'conclusion',
  '-conclusion',
] as const
export const TABS = ['metrics', 'settings', 'code', 'variants', 'recordings', 'feedback', 'history'] as const
export const STEPS = ['about', 'variants', 'analytics'] as const

const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'string')
const isIds = (value: unknown): value is number[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'number')

export interface ListSearch {
  tab?: (typeof LIST_TABS)[number] | undefined
  search?: string | undefined
  status?: Status | undefined
  /** Ids of those who made them. */
  by?: number[] | undefined
  tags?: string[] | undefined
  without?: string[] | undefined
  archived?: boolean | undefined
  order?: (typeof ORDERS)[number] | undefined
  /** From 1 on. */
  page?: number | undefined
  /** Leads to the page for a new one. */
  new?: boolean | undefined
}

/** Names of tabs that were in links before. */
const OLD_TABS: Record<string, Pick<ListSearch, 'tab' | 'archived'>> = { archived: { archived: true }, metrics: { tab: 'shared-metrics' } }

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    tab: searchOneOf(search.tab, LIST_TABS),
    search: searchText(search.search),
    status: searchOneOf(search.status, STATUSES),
    by: searchJson(search.by, isIds),
    tags: searchJson(search.tags, isTexts),
    without: searchJson(search.without, isTexts),
    archived: searchFlag(search.archived),
    order: searchOneOf(search.order, ORDERS),
    page: searchNumber(search.page),
    new: searchFlag(search.new),
    ...OLD_TABS[searchText(search.tab) ?? ''],
  }),
  beforeLoad: ({ search, params }) => {
    if (search.new) throw redirect({ to: '/project/$teamId/experiments/new', params: { teamId: params.teamId }, search: {}, replace: true })
  },
  component: lazyRouteComponent(() => import('./list-page'), 'ExperimentsPage'),
})

export interface NewSearch {
  step?: (typeof STEPS)[number] | undefined
  /** Key of a flag to use. */
  flag?: string | undefined
}
const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments/new',
  validateSearch: (search: Record<string, unknown>): NewSearch => ({
    step: searchOneOf(search.step, STEPS),
    flag: searchText(search.flag),
  }),
  component: lazyRouteComponent(() => import('./new-page'), 'NewExperimentPage'),
})

export interface ExperimentSearch {
  tab?: (typeof TABS)[number] | undefined
  /** Whose recordings are shown. */
  variant?: string | undefined
}
const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments/$experimentId',
  validateSearch: (search: Record<string, unknown>): ExperimentSearch => ({
    tab: searchOneOf(search.tab, TABS),
    variant: searchText(search.variant),
  }),
  component: lazyRouteComponent(() => import('./detail-page'), 'ExperimentPage'),
})

export interface SharedMetricSearch {
  /** Id of the metric to start from. */
  from?: number | undefined
}
const newShared = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments/shared-metrics/new',
  validateSearch: (search: Record<string, unknown>): SharedMetricSearch => ({ from: searchNumber(search.from) }),
  component: lazyRouteComponent(() => import('./shared-metric-page'), 'NewSharedMetricPage'),
})
const oneShared = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments/shared-metrics/$metricId',
  component: lazyRouteComponent(() => import('./shared-metric-page'), 'SharedMetricPage'),
})

export const routes = [list, create, detail, newShared, oneShared] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    experiments: typeof routes
  }
}
