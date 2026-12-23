import type { Redirect } from '@/app/redirects'

/** Tabs of PostHog that are in the path there. */
export const redirects: readonly Redirect[] = [
  ['groups/:index/:key/*', 'groups/:index/:key'],
  ['persons/:id/*', 'persons/:id'],
]
