import { usePages } from '@/api/pages'
import { projectPath, request } from '@/api/request'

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
  /** Not sent for a note on one insight or dashboard, which stays there. */
  scope?: 'project' | 'organization'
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
