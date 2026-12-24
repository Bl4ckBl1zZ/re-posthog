import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['data-management/annotations', 'annotations'],
  ['data-management/annotations/:id', 'annotations?note=:id'],
  ['annotations/:id', 'annotations?note=:id'],
]
