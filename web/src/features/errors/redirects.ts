import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['error_tracking/alerts/*', 'error_tracking/configuration'],
  ['settings/environment-error-tracking', 'error_tracking/configuration'],
]
