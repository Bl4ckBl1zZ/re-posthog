import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['settings/user-api-keys', 'settings/api-keys'],
  ['settings/user-*', 'settings/account'],
  ['settings/user', 'settings/account'],
  ['me/settings', 'settings/account'],
  ['settings/organization-members', 'settings/members'],
  ['settings/organization-invites', 'settings/members'],
  ['settings/organization-*', 'settings/organization'],
  ['organization/members', 'settings/members'],
  ['organization/*', 'settings/organization'],
  ['settings/project-api-keys', 'settings/server-keys'],
  ['settings/project-*', 'settings/project'],
  ['settings/environment-*', 'settings/project'],
  ['settings/environment', 'settings/project'],
]
