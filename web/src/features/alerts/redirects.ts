import type { Redirect } from '@/app/redirects'

/** PostHog has the form for a new one behind an address of its own. */
export const redirects: readonly Redirect[] = [
  ['subscriptions/new', 'subscriptions'],
  ['subscriptions/:id/edit', 'subscriptions/:id'],
]
