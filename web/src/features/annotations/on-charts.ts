import { queryOptions, useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'

import type { QueryNode } from '@/api/query'
import { type Page, projectPath, request } from '@/api/request'
import type { Annotation as ChartNote } from '@/charts'
import { displayOf, isInsightQuery, isTotal, sourceOf } from '@/features/insights/query'

import { type Annotation, annotationsKey } from './api'

/** Where a chart is drawn. */
export interface Place {
  /** `null` for one that is not saved. */
  insight: number | null
  /** The dashboard it is a tile of, or all that have it if it is on its own page. */
  dashboards: readonly number[]
}

/** What a query shows of them: the level it asks for, `null` for all, or `false` for none. As in PostHog. */
function levelOf(query: QueryNode): string | null | false {
  const source = sourceOf(query)
  if (source.kind === 'HogQLQuery') {
    const { showAnnotations, annotationsScope } = (query.chartSettings ?? {}) as { showAnnotations?: unknown; annotationsScope?: unknown }
    return showAnnotations === true && (typeof annotationsScope === 'string' ? annotationsScope : null)
  }
  if (!isInsightQuery(source)) return false
  const isTrend = source.kind === 'TrendsQuery' && !isTotal(displayOf(source))
  const isFunnel = source.kind === 'FunnelsQuery' && source.funnelsFilter?.funnelVizType === 'trends'
  const filter = isTrend ? (source.trendsFilter ?? {}) : isFunnel ? source.funnelsFilter! : { showAnnotations: false }
  return filter.showAnnotations === false ? false : (filter.annotationsScope ?? null)
}

export function notesFor(notes: readonly Annotation[], query: QueryNode, { insight, dashboards }: Place): ChartNote[] {
  const level = levelOf(query)
  if (level === false) return []
  return notes
    .filter(({ scope, dashboard_item, dashboard_id, hidden_in_user_interface }) => {
      if (hidden_in_user_interface || (level !== null && scope !== level)) return false
      const isHere = dashboard_item !== null && dashboard_item === insight
      if (scope === 'dashboard_item') return isHere
      return scope !== 'dashboard' || isHere || (dashboard_id !== null && dashboards.includes(dashboard_id))
    })
    .map(({ id, date_marker, content, emoji }) => ({ id, date: date_marker, content: emoji ? `${emoji} ${content}` : content }))
}

/** The newest ones of the project, once for all charts of a page. */
export const notesQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...annotationsKey(teamId), 'on charts'],
    queryFn: async ({ signal }) => (await request<Page<Annotation>>('GET', projectPath(teamId, 'annotations/'), { query: { limit: 1000 }, signal })).results,
    staleTime: 60_000,
  })

const NONE: ChartNote[] = []

/** Annotations for the chart of an insight. Without an answer there are none, as they only say more. */
export function useNotes(teamId: number, query: QueryNode | null, { insight, dashboards }: Place): ChartNote[] {
  const isShown = query !== null && levelOf(query) !== false
  const { data } = useQuery({ ...notesQuery(teamId), enabled: isShown })
  const places = dashboards.join()
  return useMemo(
    () => (data && query && isShown ? notesFor(data, query, { insight, dashboards: places ? places.split(',').map(Number) : [] }) : NONE),
    [data, query, isShown, insight, places],
  )
}
