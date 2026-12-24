import type { Redirect } from '@/app/redirects'

/** Destinations have moved between menus of PostHog, and each time their addresses have changed. */
export const redirects: readonly Redirect[] = [
  ['data-management/destinations', 'destinations'],
  ['data-management/destinations/*', 'destinations'],
  ['functions/new/*', 'destinations/new'],
  ['functions/:id', 'destinations/:id'],
  ['functions/:id/*', 'destinations/:id'],
  ['pipeline', 'destinations'],
  ['pipeline/overview', 'destinations'],
  ['pipeline/destinations', 'destinations'],
  ['pipeline/history', 'destinations?tab=history'],
  ['pipeline/new', 'destinations/new'],
  ['pipeline/new/destination*', 'destinations/new'],
  // The id of a function had `hog-` before it here. The page takes both.
  ['pipeline/destinations/:id', 'destinations/:id'],
  ['pipeline/destinations/:id/*', 'destinations/:id'],
  ['pipeline/batch-exports/:id', 'batch_exports/:id'],
  ['pipeline/batch-exports/:id/*', 'batch_exports/:id'],
  ['pipeline/batch_exports/:id', 'batch_exports/:id'],
  ['pipeline/batch_exports/:id/*', 'batch_exports/:id'],
  ['data-pipelines', 'destinations'],
  ['data-pipelines/overview', 'destinations'],
  ['data-pipelines/destinations', 'destinations'],
  ['data-pipelines/history', 'destinations?tab=history'],
  ['data-pipelines/new/destination*', 'destinations/new'],
  ['batch_exports', 'destinations?tab=exports'],
  ['batch_exports/:id/*', 'batch_exports/:id'],
  ['batch-exports/new', 'batch_exports/new'],
  ['batch-exports/new/*', 'batch_exports/new'],
  ['batch-exports/:id', 'batch_exports/:id'],
]
