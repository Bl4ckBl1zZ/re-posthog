import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['events', 'activity/live'],
  ['activity', 'activity/live'],
  ['activity/explore', 'activity/live'],
]
