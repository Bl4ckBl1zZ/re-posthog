import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['dashboards', 'dashboard'],
  ['dashboards/:id', 'dashboard/:id'],
  ['dashboard/:id/sharing', 'dashboard/:id?open=sharing'],
  ['dashboard/:id/subscriptions', 'dashboard/:id?open=subscriptions'],
  ['dashboard/:id/subscriptions/:subscription', 'dashboard/:id?open=subscriptions&subscription=:subscription'],
  ['dashboard/:id/tiles/:tile', 'dashboard/:id?tile=:tile'],
  ['dashboard/templates', 'dashboard?templates=true'],
  ['dashboard/:id/*', 'dashboard/:id'],
  ['project-homepage', 'home'],
]
