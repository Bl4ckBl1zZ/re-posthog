import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['data-management', 'data-management/events'],
  // The page of a definition has its own panel to edit it.
  ['data-management/events/:id/edit', 'data-management/events/:id'],
  ['data-management/properties/:id/edit', 'data-management/properties/:id'],
]
