import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['settings/user-notifications', 'settings/notifications'],
  ['settings/user-reminders', 'settings/notifications#reminders'],
  ['settings/environment-access-control', 'settings/project#who-has-access'],
  ['settings/project-access-control', 'settings/project#who-has-access'],
]
