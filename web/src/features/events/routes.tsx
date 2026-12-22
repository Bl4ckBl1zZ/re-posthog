import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

interface LiveSearch {
  event?: string | undefined
  person?: string | undefined
}

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

const live = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/live',
  validateSearch: (search: Record<string, unknown>): LiveSearch => ({
    event: text(search.event),
    person: text(search.person),
  }),
  component: lazyRouteComponent(() => import('./live-page'), 'LivePage'),
})

export const routes = [live] as const
