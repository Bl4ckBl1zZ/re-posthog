import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  // Tabs of PostHog that only some see.
  ['web/page-performance', 'web'],
  ['web/bots', 'web'],
  ['web/agents', 'web'],
  ['activity/sessions', 'web/sessions'],
]
