import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['web/page-performance', 'web/web-vitals'],
  ['web/page-reports', 'web'],
  ['activity/sessions', 'web/sessions'],
]
