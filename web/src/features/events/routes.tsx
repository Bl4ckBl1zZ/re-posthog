import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

interface LiveSearch {
  event?: string
  person?: string
}

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

const live = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/live',
  validateSearch: (search: Record<string, unknown>): LiveSearch => {
    const event = text(search.event)
    const person = text(search.person)
    return { ...(event !== undefined && { event }), ...(person !== undefined && { person }) }
  },
  component: lazyRouteComponent(() => import('./live-page'), 'LivePage'),
})

export const routes = [live] as const
