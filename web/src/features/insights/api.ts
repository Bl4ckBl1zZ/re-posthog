import { queryOptions } from '@tanstack/react-query'

import { type Pages, usePages } from '@/api/pages'
import type { QueryNode } from '@/api/query'
import { type Page, projectPath, request } from '@/api/request'

import type { ImportLoss } from './loss'
import type { InsightType } from './query'

export interface Person {
  id: number
  first_name: string
  email: string
}

export interface Insight {
  id: number
  /** In addresses. */
  short_id: string
  name: string
  description: string
  query: QueryNode | null
  favorited: boolean
  saved: boolean
  deleted: boolean
  tags: string[]
  created_at: string
  created_by: Person | null
  last_modified_at: string
  last_modified_by: Person | null
  last_viewed_at: string | null
  dashboards: number[]
  import_loss?: ImportLoss
}

export interface InsightChanges {
  name?: string
  description?: string
  query?: QueryNode
  favorited?: boolean
  deleted?: boolean
  tags?: string[]
  dashboards?: number[]
  /** `null`: somebody has checked the insight, so the note is no longer needed. */
  import_loss?: null
}

export interface InsightFilter {
  search?: string | undefined
  type?: InsightType | undefined
  favorited?: boolean | undefined
  /** Only those of the person who is signed in. */
  mine?: boolean | undefined
  tag?: string | undefined
  /** A column, with `-` for the reverse. */
  order?: string | undefined
}

const path = (teamId: number, rest = '') => projectPath(teamId, `insights/${rest}`)

export function useInsights(teamId: number, { search, type, favorited, mine, tag, order }: InsightFilter): Pages<Insight> {
  const query = {
    saved: true,
    limit: 50,
    order: order ?? '-last_modified_at',
    search,
    insight: type,
    favorited: favorited ? true : undefined,
    user: mine ? true : undefined,
    tags: tag === undefined ? undefined : JSON.stringify([tag]),
  }
  return usePages<Insight>(['insights', teamId, 'list', query], path(teamId), query)
}

export const insightQuery = (teamId: number, shortId: string) =>
  queryOptions({
    queryKey: ['insights', teamId, 'one', shortId],
    queryFn: ({ signal }) => request<Insight>('GET', path(teamId, `${encodeURIComponent(shortId)}/`), { signal }),
  })

export const createInsight = (teamId: number, body: InsightChanges & { query: QueryNode; copy_of?: number }) =>
  request<Insight>('POST', path(teamId), { body: { ...body, saved: true } })

export const updateInsight = (teamId: number, shortId: string, body: InsightChanges) =>
  request<Insight>('PATCH', path(teamId, `${encodeURIComponent(shortId)}/`), { body })

/** Adds or removes one dashboard. The server takes the whole list, so the newest one is read first. */
export async function putOnDashboard(teamId: number, id: number, dashboard: number, isOn: boolean): Promise<Insight> {
  const { dashboards } = await request<Insight>('GET', path(teamId, `${id}/`))
  const others = dashboards.filter((other) => other !== dashboard)
  return updateInsight(teamId, String(id), { dashboards: isOn ? [...others, dashboard] : others })
}

export const markViewed = (teamId: number, id: number) =>
  request<void>('POST', path(teamId, 'viewed/'), { body: { insight_ids: [id] } })

export interface HistoryEntry {
  id: string
  user: Person | null
  activity: string
  detail: { name?: string | null; changes?: { field?: string }[] | null } | null
  created_at: string
}

export const historyQuery = (teamId: number, shortId: string) =>
  queryOptions({
    queryKey: ['insights', teamId, 'history', shortId],
    queryFn: ({ signal }) =>
      request<Pick<Page<HistoryEntry>, 'results'>>('GET', path(teamId, `${encodeURIComponent(shortId)}/activity/`), {
        query: { limit: 50 },
        signal,
      }),
  })
