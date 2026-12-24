import type { DashboardSummary } from './api'

export interface ListFilter {
  /** The one who looks, for only one's own. */
  mine?: number | undefined
  pinned?: boolean | undefined
  shared?: boolean | undefined
  tags?: readonly string[] | undefined
  created_by?: number | undefined
  /** With everything below it. */
  folder?: string | undefined
}

/** Whether a dashboard is shown. One tag of several is enough, as in PostHog. */
export function fits(row: Pick<DashboardSummary, 'pinned' | 'is_shared' | 'tags' | 'created_by'>, { mine, pinned, shared, tags, created_by, folder }: ListFilter, path: string | undefined): boolean {
  if (mine !== undefined && row.created_by?.id !== mine) return false
  if (pinned && !row.pinned) return false
  if (shared && !row.is_shared) return false
  if (tags && !tags.some((tag) => row.tags.includes(tag))) return false
  if (created_by !== undefined && row.created_by?.id !== created_by) return false
  return folder === undefined || path === folder || (path?.startsWith(`${folder}/`) ?? false)
}
