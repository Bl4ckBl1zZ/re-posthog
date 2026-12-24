import { keepPreviousData, queryOptions } from '@tanstack/react-query'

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
  /** With at least one of these. */
  tags?: string[] | undefined
  /** Numbers of the people who made them. */
  created_by?: number[] | undefined
  /** A column, with `-` for the reverse. */
  order?: string | undefined
}

const path = (teamId: number, rest = '') => projectPath(teamId, `insights/${rest}`)

export const PAGE_SIZE = 30

/** One page of the list, from 1. The page before stays in sight until it is there. */
export const insightsQuery = (teamId: number, { search, type, favorited, mine, tags, created_by, order }: InsightFilter, page: number) => {
  const query = {
    saved: true,
    // They are on the page of logs, and go with their alert.
    hide_log_alerts: true,
    limit: PAGE_SIZE,
    offset: page > 1 ? (page - 1) * PAGE_SIZE : undefined,
    order: order ?? '-last_modified_at',
    search,
    insight: type,
    favorited: favorited ? true : undefined,
    user: mine ? true : undefined,
    tags: tags && tags.length > 0 ? JSON.stringify(tags) : undefined,
    created_by: created_by && created_by.length > 0 && !mine ? JSON.stringify(created_by) : undefined,
  }
  return queryOptions({
    queryKey: ['insights', teamId, 'list', query],
    queryFn: ({ signal }) => request<Page<Insight>>('GET', path(teamId), { query, signal }),
    placeholderData: keepPreviousData,
  })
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
