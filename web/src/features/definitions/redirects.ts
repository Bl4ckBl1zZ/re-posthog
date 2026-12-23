import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['data-management', 'data-management/events'],
  ['data-management/events/*', 'data-management/events'],
  ['data-management/properties/*', 'data-management/properties'],
]
