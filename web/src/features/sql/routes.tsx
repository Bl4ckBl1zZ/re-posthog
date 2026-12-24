import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchNumber, searchText } from '@/lib/search'

/** What a link can open in a tab. The page itself keeps its state behind the `#`: see `address.ts`. */
export interface SqlSearch {
  q?: string | undefined
  /** Short id of an insight. */
  insight?: string | undefined
  /** The dashboard that a new insight is made for. */
  dashboard?: number | undefined
  /** What the insight is called until somebody changes it. */
  name?: string | undefined
  /** An empty tab. */
  new?: boolean | undefined
  /** Of links of PostHog, see below. */
  open_query?: undefined
  open_insight?: undefined
}

export interface VariablesSearch {
  /** Opens the dialog for a new variable. */
  new?: boolean | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'sql',
  validateSearch: (search: Record<string, unknown>): SqlSearch => ({
    // PostHog calls them `open_query` and `open_insight`.
    q: searchText(search.q) ?? searchText(search.open_query),
    insight: searchText(search.insight) ?? searchText(search.open_insight),
    // They would stay in the address, and come back when the others go.
    open_query: undefined,
    open_insight: undefined,
    dashboard: searchNumber(search.dashboard),
    name: searchText(search.name),
    new: searchFlag(search.new),
  }),
  component: lazyRouteComponent(() => import('./sql-page'), 'SqlPage'),
})

const variables = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/variables',
  validateSearch: (search: Record<string, unknown>): VariablesSearch => ({ new: searchFlag(search.new) }),
  component: lazyRouteComponent(() => import('./variables-page'), 'VariablesPage'),
})

/** `new` is the address of one that does not exist yet. */
const variable = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/variables/$id',
  component: lazyRouteComponent(() => import('./variables-page'), 'VariablePage'),
})

export const routes = [list, variables, variable] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    sql: typeof routes
  }
}
