import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'
import type { Author, Reference } from '@/features/definitions/api'
import { eventLabel } from '@/lib/labels'

export type Matching = 'exact' | 'contains' | 'regex'

/** One way to match. All that is given has to fit the event. */
export interface ActionStep {
  event?: string | null
  properties?: PropertyFilter[]
  /** These four are about the element that was clicked, so they need `$autocapture`. */
  selector?: string | null
  tag_name?: string | null
  text?: string | null
  text_matching?: Matching | null
  href?: string | null
  href_matching?: Matching | null
  url?: string | null
  url_matching?: Matching | null
}

export interface Action {
  id: number
  name: string
  description: string
  tags: string[]
  steps: ActionStep[]
  created_at: string
  updated_at: string
  created_by: Author | null
  deleted: boolean
  pinned_at: string | null
}

export type ActionChange = Partial<Pick<Action, 'name' | 'description' | 'tags' | 'steps' | 'pinned_at' | 'deleted'>>

export const AUTOCAPTURE = '$autocapture'

export const actionsQuery = (teamId: number, search = '') =>
  queryOptions({
    queryKey: ['actions', teamId, 'list', search],
    queryFn: ({ signal }) =>
      request<Page<Action>>('GET', projectPath(teamId, 'actions/'), { query: { search, limit: 1000 }, signal }),
  })

export const actionQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: ['actions', teamId, 'one', id],
    queryFn: ({ signal }) => request<Action>('GET', projectPath(teamId, `actions/${id}/`), { signal }),
  })

export const createAction = (teamId: number, body: ActionChange) =>
  request<Action>('POST', projectPath(teamId, 'actions/'), { body })

export const updateAction = (teamId: number, id: number, body: ActionChange) =>
  request<Action>('PATCH', projectPath(teamId, `actions/${id}/`), { body })

/** Insights, experiments, cohorts and others that use it. */
export const actionReferencesQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: ['actions', teamId, 'references', id],
    queryFn: async ({ signal }) =>
      (await request<{ results: Reference[] }>('GET', projectPath(teamId, `actions/${id}/references/`), { signal })).results,
  })

export interface MatchingEvent {
  uuid: string
  event: string
  distinct_id: string
  person_id: string | null
  timestamp: string
  url: string | null
  text: string | null
  library: string | null
}

const SHOWN = 50

/** The newest events of the last 24 hours that these steps match, saved or not. */
export const previewQuery = (teamId: number, steps: ActionStep[]) =>
  queryOptions({
    queryKey: ['actions', teamId, 'preview', steps],
    queryFn: ({ signal }) =>
      request<{ count: number; results: MatchingEvent[] }>('POST', projectPath(teamId, 'actions/preview/'), {
        body: { steps, hours: 24, limit: SHOWN },
        signal,
      }),
    // A search over a day of events. Not again whenever somebody comes back to the tab.
    staleTime: 60_000,
    retry: false,
  })

const MATCHES: Record<Matching, string> = { exact: 'equals', contains: 'contains', regex: 'matches regex' }

/** One line about a step, for lists. */
export function describeStep(step: ActionStep): string {
  const parts: string[] = []
  if (step.text) parts.push(`text ${MATCHES[step.text_matching ?? 'exact']} "${step.text}"`)
  if (step.selector) parts.push(`selector ${step.selector}`)
  if (step.tag_name) parts.push(`tag ${step.tag_name}`)
  if (step.href) parts.push(`link ${MATCHES[step.href_matching ?? 'exact']} "${step.href}"`)
  if (step.url) parts.push(`URL ${MATCHES[step.url_matching ?? 'contains']} "${step.url}"`)
  const count = step.properties?.length ?? 0
  if (count > 0) parts.push(count === 1 ? '1 filter' : `${count} filters`)
  const name = step.event ? eventLabel(step.event) : 'Any event'
  return parts.length === 0 ? name : `${name} where ${parts.join(' and ')}`
}
