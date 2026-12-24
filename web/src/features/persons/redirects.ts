import type { Redirect } from '@/app/redirects'

/** Tabs of PostHog that are in the path there. */
export const redirects: readonly Redirect[] = [
  ['groups/:index/:key/events', 'groups/:index/:key?tab=events'],
  ['groups/:index/:key/sessionRecordings', 'groups/:index/:key?tab=recordings'],
  ['groups/:index/:key/related', 'groups/:index/:key?tab=people'],
  ['groups/:index/:key/featureFlags', 'groups/:index/:key?tab=flags'],
  ['groups/:index/:key/history', 'groups/:index/:key?tab=history'],
  ['groups/:index/:key/*', 'groups/:index/:key'],
  ['persons/:id/*', 'persons/:id'],
]
