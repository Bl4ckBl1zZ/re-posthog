import { queryOptions } from '@tanstack/react-query'

import { usePages } from '@/api/pages'
import { projectPath, request } from '@/api/request'

/** What a note says at most here. Those that came with more text keep it. */
export const MOST_LETTERS = 400

export type AnnotationScope = 'dashboard_item' | 'dashboard' | 'project' | 'organization'

export interface Annotation {
  id: number
  content: string
  /** The time on the chart. */
  date_marker: string
  scope: AnnotationScope
  /** Id of the insight. */
  dashboard_item: number | null
  insight_short_id: string | null
  insight_name: string | null
  dashboard_id: number | null
  dashboard_name: string | null
  emoji: string | null
  hidden_in_user_interface: boolean
  created_by: { first_name?: string; email?: string } | null
  created_at: string
}

export interface AnnotationDraft {
  content: string
  date_marker: string
  emoji?: string | null
  /** With the id of the insight or dashboard, if it is for one. */
  scope?: AnnotationScope
  dashboard_item?: number | null
  dashboard_id?: number | null
}

export const annotationsKey = (teamId: number) => ['annotations', teamId] as const

export const useAnnotations = (teamId: number, search: string, scope: AnnotationScope | null) =>
  usePages<Annotation>([...annotationsKey(teamId), search, scope], projectPath(teamId, 'annotations/'), { search, scope })

export const saveAnnotation = (teamId: number, id: number | null, draft: AnnotationDraft) =>
  id === null
    ? request<Annotation>('POST', projectPath(teamId, 'annotations/'), { body: draft })
    : request<Annotation>('PATCH', projectPath(teamId, `annotations/${id}/`), { body: draft })

export const deleteAnnotation = (teamId: number, id: number) =>
  request('DELETE', projectPath(teamId, `annotations/${id}/`))

/** The way back after deleting one. */
export const restoreAnnotation = (teamId: number, id: number) =>
  request<Annotation>('PATCH', projectPath(teamId, `annotations/${id}/`), { body: { deleted: false } })

export const annotationQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: [...annotationsKey(teamId), 'one', id],
    queryFn: ({ signal }) => request<Annotation>('GET', projectPath(teamId, `annotations/${id}/`), { signal }),
  })
