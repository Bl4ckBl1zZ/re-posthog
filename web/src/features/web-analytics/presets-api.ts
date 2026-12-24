import { queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'

/** Filters of web analytics under a name, for everybody in the project. */
export interface Preset {
  id: number
  short_id: string
  name: string
  description: string
  pinned: boolean
  /** As `savedFilters` makes them. Those from elsewhere can have anything. */
  filters: Record<string, unknown>
  last_modified_at: string
}

export type PresetChange = Partial<Pick<Preset, 'name' | 'description' | 'pinned' | 'filters'>>

const path = (teamId: number, id?: string) =>
  projectPath(teamId, `web_analytics_filter_presets/${id === undefined ? '' : `${encodeURIComponent(id)}/`}`)

export const presetsKey = (teamId: number) => ['web-presets', teamId] as const

export const presetsQuery = (teamId: number) =>
  queryOptions({
    queryKey: presetsKey(teamId),
    queryFn: async ({ signal }) => (await request<{ results: Preset[] }>('GET', path(teamId), { signal })).results,
  })

export const createPreset = (teamId: number, body: PresetChange) => request<Preset>('POST', path(teamId), { body })
export const changePreset = (teamId: number, id: string, body: PresetChange) => request<Preset>('PATCH', path(teamId, id), { body })
export const deletePreset = (teamId: number, id: string) => request<undefined>('DELETE', path(teamId, id))
