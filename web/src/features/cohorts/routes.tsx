import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchNumber, searchOneOf, searchText } from '@/lib/search'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'cohorts',
  validateSearch: (search: Record<string, unknown>): { search?: string | undefined } => ({
    search: searchText(search.search),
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
  /** Page of the list of members. */
  validateSearch: (search: Record<string, unknown>): { page?: number | undefined } => ({
    page: searchNumber(search.page),
  }),
  component: lazyRouteComponent(() => import('./cohort-page'), 'CohortPage'),
})

export const routes = [list, create, detail] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    cohorts: typeof routes
  }
}
