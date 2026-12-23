import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf, searchText } from '@/lib/search'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys',
  validateSearch: (search: Record<string, unknown>): { tab?: 'archived' | undefined; search?: string | undefined } => ({
    tab: searchOneOf(search.tab, ['archived']),
    search: searchText(search.search),
  }),
  component: lazyRouteComponent(() => import('./surveys-page'), 'SurveysPage'),
})

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys/new',
  component: lazyRouteComponent(() => import('./editor-page'), 'NewSurveyPage'),
})

interface SurveySearch {
  tab?: 'responses' | 'setup' | undefined
  from?: string | undefined
  to?: string | undefined
}

const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys/$surveyId',
  validateSearch: (search: Record<string, unknown>): SurveySearch => ({
    tab: searchOneOf(search.tab, ['responses', 'setup']),
    from: searchText(search.from),
    to: searchText(search.to),
  }),
  component: lazyRouteComponent(() => import('./survey-page'), 'SurveyPage'),
})

const edit = createRoute({
  getParentRoute: () => projectRoute,
  path: 'surveys/$surveyId/edit',
  component: lazyRouteComponent(() => import('./editor-page'), 'EditSurveyPage'),
})

export const routes = [list, create, one, edit] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    surveys: typeof routes
  }
}
