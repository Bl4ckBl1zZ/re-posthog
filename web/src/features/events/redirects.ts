import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['events', 'activity/explore'],
  ['activity', 'activity/explore'],
  // An event has no page of its own here: the id alone does not say when it was.
  ['events/:id/:time', 'activity/explore?open=:time|:id'],
  ['sessions', 'activity/sessions'],
  ['sessions/:id', 'activity/sessions/:id'],
]
