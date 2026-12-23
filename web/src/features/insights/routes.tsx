import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import type { QueryNode } from '@/api/query'
import { projectRoute } from '@/app/routes'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

const TYPES = ['TRENDS', 'FUNNELS', 'RETENTION', 'PATHS', 'STICKINESS', 'LIFECYCLE', 'SQL', 'JSON'] as const

export interface ListSearch {
  search?: string | undefined
  type?: (typeof TYPES)[number] | undefined
  favorited?: boolean | undefined
  mine?: boolean | undefined
  tag?: string | undefined
  order?: string | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    search: searchText(search.search),
    type: searchOneOf(search.type, TYPES),
    favorited: searchFlag(search.favorited),
    mine: searchFlag(search.mine),
    tag: searchText(search.tag),
    order: searchOneOf(search.order, ['name', '-name', 'created_by', '-created_by', 'last_modified_at', '-last_modified_at']),
  }),
  component: lazyRouteComponent(() => import('./insights-page'), 'InsightsPage'),
})

const isQuery = (value: unknown): value is QueryNode =>
  typeof value === 'object' && value !== null && 'kind' in value && typeof value.kind === 'string'

export interface EditorSearch {
  /** A query that is not saved. */
  q?: QueryNode | undefined
}

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights/new',
  validateSearch: (search: Record<string, unknown>): EditorSearch & Pick<ListSearch, 'type'> => ({
    type: searchOneOf(search.type, TYPES),
    q: searchJson(search.q, isQuery),
  }),
  component: lazyRouteComponent(() => import('./insight-page'), 'NewInsightPage'),
})

const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights/$shortId',
  validateSearch: (search: Record<string, unknown>): EditorSearch => ({ q: searchJson(search.q, isQuery) }),
  component: lazyRouteComponent(() => import('./insight-page'), 'InsightPage'),
})

export const routes = [list, create, one] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    insights: typeof routes
  }
}
