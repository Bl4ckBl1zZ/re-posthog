import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchJson, searchNumber, searchText } from '@/lib/search'

const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((one) => typeof one === 'string')

interface ListSearch {
  search?: string | undefined
  tags?: string[] | undefined
  /** Ids of who made them. */
  by?: string[] | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'actions',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    search: searchText(search.search),
    tags: searchJson(search.tags, isTexts),
    by: searchJson(search.by, isTexts),
  }),
  component: lazyRouteComponent(() => import('./actions-page'), 'ActionsPage'),
})

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'actions/new',
  /** `from`: the action that it starts as a copy of. */
  validateSearch: (search: Record<string, unknown>): { from?: number | undefined } => ({ from: searchNumber(search.from) }),
  component: lazyRouteComponent(() => import('./action-page'), 'NewActionPage'),
})

const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'actions/$actionId',
  component: lazyRouteComponent(() => import('./action-page'), 'ActionPage'),
})

export const routes = [list, create, detail] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    actions: typeof routes
  }
}
