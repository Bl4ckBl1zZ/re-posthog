import type { Redirect } from '@/app/redirects'

export const redirects: readonly Redirect[] = [
  ['surveys/guided/new', 'surveys/new'],
  ['surveys/guided/:id', 'surveys/:id/edit'],
  ['survey_templates', 'surveys/new'],
]
