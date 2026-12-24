import { queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'

/** Which table a view is for. Views of one are not offered in another. */
export type ViewContext = 'events' | 'sessions' | 'persons' | `groups:${number}` | 'person-events' | 'person-exceptions' | 'person-surveys' | 'group-events' | 'cohort-persons'

/** What a view brings back. */
export interface ViewState {
  columns: string[]
  /** The parts of the address that narrow the list down. */
  filters: Record<string, unknown>
  /** HogQL with a direction, such as `event ASC`. */
  order_by: string[] | null
}

export interface SavedView extends ViewState {
  id: string
  context: string
  name: string
  is_shared: boolean
  /** Only the one who made it may change it. */
  can_edit: boolean
  created_by: string | null
  created_at: string
  updated_at: string
}

const path = (teamId: number, rest = '') => projectPath(teamId, `saved_views/${rest}`)
export const viewsKey = (teamId: number, context: ViewContext) => ['saved-views', teamId, context] as const

export const viewsQuery = (teamId: number, context: ViewContext) =>
  queryOptions({
    queryKey: viewsKey(teamId, context),
    queryFn: ({ signal }) => request<SavedView[]>('GET', path(teamId), { query: { context }, signal }),
    staleTime: 60_000,
  })

export const createView = (teamId: number, view: ViewState & { context: ViewContext; name: string; is_shared: boolean }) =>
  request<SavedView>('POST', path(teamId), { body: { ...view } })
export const updateView = (teamId: number, id: string, change: Partial<ViewState & { name: string; is_shared: boolean }>) =>
  request<SavedView>('PATCH', path(teamId, `${id}/`), { body: { ...change } })
export const deleteView = (teamId: number, id: string) => request('DELETE', path(teamId, `${id}/`))

/** Objects with the same content count as the same, in whatever order their keys are. */
export function isSameState(a: ViewState, b: ViewState): boolean {
  const text = ({ columns, filters, order_by }: ViewState) =>
    JSON.stringify([
      columns,
      Object.entries(filters)
        .filter(([, value]) => value !== undefined && value !== null)
        .sort(([x], [y]) => (x < y ? -1 : 1)),
      order_by ?? [],
    ])
  return text(a) === text(b)
}
