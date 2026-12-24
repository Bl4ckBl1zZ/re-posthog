import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useCurrentProject } from '@/app/session'
import { environmentQuery, updateEnvironment } from '@/features/settings/api'

import type { ProjectDefault } from './columns-dialog'
import { codeOf, DEFAULT_COLUMNS } from './explore'

/** Says that the columns are HogQL. Before that, PostHog kept names of properties. */
const MARK = '--v2:hogql'

/** The columns that a project has chosen for everybody, if this app can show them. */
export function readProjectColumns(stored: unknown): string[] | null {
  if (!Array.isArray(stored) || stored[0] !== MARK) return null
  const columns = stored
    .slice(1)
    .filter((column): column is string => typeof column === 'string' && codeOf(column) !== '' && codeOf(column) !== '*')
    .map((column) => (codeOf(column) === 'person' ? 'person_display_name -- Person' : column))
  return columns.length > 0 ? columns : null
}

export function useProjectColumns(): { isLoading: boolean; own: string[] | null; columns: string[]; forAll: ProjectDefault } {
  const { team, isProjectAdmin } = useCurrentProject()
  const client = useQueryClient()
  const environment = useQuery(environmentQuery(team.id))
  const own = readProjectColumns(environment.data?.settings.live_events_columns)
  return {
    isLoading: environment.isPending,
    own,
    columns: own ?? DEFAULT_COLUMNS,
    forAll: {
      label: 'Save as default for all project members',
      isAllowed: isProjectAdmin,
      save: async (columns) => {
        const changed = await updateEnvironment(team.id, { settings: { live_events_columns: [MARK, ...columns] } })
        client.setQueryData(environmentQuery(team.id).queryKey, changed)
      },
    },
  }
}
