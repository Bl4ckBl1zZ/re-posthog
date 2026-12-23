import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['dashboards', 'dashboard'],
  ['dashboards/:id', 'dashboard/:id'],
  ['dashboard/:id/*', 'dashboard/:id'],
  ['project-homepage', 'home'],
]
