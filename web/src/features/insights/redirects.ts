import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['saved_insights', 'insights'],
  ['insights/:id/edit', 'insights/:id'],
  ['insights/:id/view', 'insights/:id'],
]
