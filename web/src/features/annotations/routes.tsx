import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchNumber, searchOneOf, searchText } from '@/lib/search'

import type { AnnotationScope } from './api'

export const SCOPES = ['project', 'organization', 'dashboard', 'dashboard_item'] as const satisfies AnnotationScope[]

export const COLUMNS = ['content', 'date', 'scope', 'by', 'created'] as const
export interface AnnotationsSearch {
  q?: string | undefined
  scope?: AnnotationScope | undefined
  /** The one that is open. */
  note?: number | undefined
  sort?: (typeof COLUMNS)[number] | undefined
  ascending?: boolean | undefined
  /** The window for a new one is open. */
  new?: boolean | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'annotations',
  validateSearch: (search: Record<string, unknown>): AnnotationsSearch => ({
    q: searchText(search.q),
    scope: searchOneOf(search.scope, SCOPES),
    note: searchNumber(search.note),
    sort: searchOneOf(search.sort, COLUMNS),
    ascending: searchFlag(search.ascending),
    new: searchFlag(search.new),
  }),
  component: lazyRouteComponent(() => import('./annotations-page'), 'AnnotationsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    annotations: typeof routes
  }
}
