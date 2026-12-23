import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf, searchText } from '@/lib/search'

import type { AnnotationScope } from './api'

export const SCOPES = ['project', 'organization', 'dashboard', 'dashboard_item'] as const satisfies AnnotationScope[]

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'annotations',
  validateSearch: (search: Record<string, unknown>): { q?: string | undefined; scope?: AnnotationScope | undefined } => ({
    q: searchText(search.q),
    scope: searchOneOf(search.scope, SCOPES),
  }),
  component: lazyRouteComponent(() => import('./annotations-page'), 'AnnotationsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    annotations: typeof routes
  }
}
