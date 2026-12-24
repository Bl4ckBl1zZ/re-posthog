import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['saved_insights', 'insights'],
  ['insights/:id/view', 'insights/:id'],
]
