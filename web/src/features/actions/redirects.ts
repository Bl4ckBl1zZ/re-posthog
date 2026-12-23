import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['data-management/actions/new', 'actions/new'],
  ['data-management/actions/:id', 'actions/:id'],
  ['data-management/actions', 'actions'],
]
