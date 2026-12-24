import type { Redirect } from '@/app/redirects'

/** What stands behind the `?` is kept, and read by the pages themselves. */
export const redirects: readonly Redirect[] = [
  ['tracing', 'traces'],
  ['tracing/operation', 'traces/operation'],
  ['logs/sampling/:id', 'logs/drop-rules/:id'],
  ['logs/alerts/:id/notifications/*', 'logs/alerts/:id'],
]
