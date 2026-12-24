import type { Redirect } from '@/app/redirects'

import { MISSING } from './missing'

/** The product had three names, and each its own addresses. */
const NAMES = ['ai-observability', 'llm-analytics', 'llm-observability']

const PAGES: readonly Redirect[] = [
  ['', 'ai'],
  ['/dashboard', 'ai'],
  ['/traces', 'ai?view=traces'],
  ['/traces/:id', 'ai/traces/:id'],
  ['/generations', 'ai?view=generations'],
  ['/users', 'ai?view=users'],
  ['/errors', 'ai?view=errors'],
  ['/tools', 'ai?view=tools'],
  ['/sessions', 'ai?view=sessions'],
  ['/sessions/:id', 'ai?view=sessions&session=:id'],
  ['/prompts', 'ai/prompts'],
  ['/prompts/:name', 'ai/prompts/:name'],
  ['/settings', 'ai'],
  ['/evaluations*', 'missing/evaluations'],
  ['/playground', 'missing/playground'],
  ['/clusters*', 'missing/clusters'],
  ['/sentiment*', 'missing/reviews'],
  ['/reviews*', 'missing/reviews'],
  ['/datasets*', 'missing/evaluations'],
  ['/skills*', 'missing/skills'],
]

export const redirects: readonly Redirect[] = [
  ...NAMES.flatMap((name) => PAGES.map(([from, to]): Redirect => [`${name}${from}`, to])),
  ['prompt-management', 'ai/prompts'],
  ['prompt-management/prompts', 'ai/prompts'],
  ['prompt-management/prompts/:name', 'ai/prompts/:name'],
  ['prompt-management/skills*', 'missing/skills'],
  ['ai-evals/playground', 'missing/playground'],
  ['ai-evals/reviews*', 'missing/reviews'],
  ['ai-evals/clusters*', 'missing/clusters'],
  ['ai-evals*', 'missing/evaluations'],
  ...Object.entries(MISSING).flatMap(([id, { addresses }]) =>
    addresses.flatMap((address): Redirect[] => [
      [address, `missing/${id}`],
      [`${address}/*`, `missing/${id}`],
    ]),
  ),
]
