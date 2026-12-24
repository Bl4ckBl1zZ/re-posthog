import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchJson, searchOneOf, searchText } from '@/lib/search'

const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((one) => typeof one === 'string')

interface ListSearch {
  search?: string | undefined
  type?: 'static' | 'dynamic' | undefined
  /** Ids of who made them. */
  by?: string[] | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'cohorts',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    search: searchText(search.search),
    type: searchOneOf(search.type, ['static', 'dynamic']),
    by: searchJson(search.by, isTexts),
  }),
  component: lazyRouteComponent(() => import('./cohorts-page'), 'CohortsPage'),
})

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'cohorts/new',
  validateSearch: (search: Record<string, unknown>): { type?: 'static' | undefined } => ({
    type: searchOneOf(search.type, ['static']),
  }),
  component: lazyRouteComponent(() => import('./new-cohort-page'), 'NewCohortPage'),
})

const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'cohorts/$cohortId',
  validateSearch: (search: Record<string, unknown>): { tab?: 'history' | undefined } => ({
    tab: searchOneOf(search.tab, ['history']),
  }),
  component: lazyRouteComponent(() => import('./cohort-page'), 'CohortPage'),
})

export const routes = [list, create, detail] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    cohorts: typeof routes
  }
}
