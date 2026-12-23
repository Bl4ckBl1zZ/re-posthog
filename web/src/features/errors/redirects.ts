import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['error_tracking/configuration', 'error_tracking/rules'],
  ['settings/environment-error-tracking', 'error_tracking/rules'],
]
