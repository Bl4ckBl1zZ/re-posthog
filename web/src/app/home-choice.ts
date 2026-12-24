import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { projectPath, request } from '@/api/request'
import { toast } from '@/components/toast'
import { type Home, homeQuery } from '@/features/dashboards/api'

import { homePath, usePrefs } from './prefs'
import { useTeamId } from './session'

/** The own start page of this person in this project. For the sidebar, and for "Set as your homepage" at a dashboard. */
export function useHomeChoice() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { prefs, change } = usePrefs()
  // Asked for only if it matters.
  const home = useQuery({ ...homeQuery(teamId), enabled: prefs.home === 'dashboard' })
  const dashboard = home.data?.primary_dashboard ?? null
  const choose = useMutation({
    mutationFn: (id: number | null) =>
      request<Home>('PATCH', projectPath(teamId, 'home/'), { body: id === null ? { use_project: true } : { primary_dashboard: id } }),
    onSuccess: (next) => client.setQueryData(homeQuery(teamId).queryKey, next),
    onError: (error) => toast.error('This could not be saved', error.message),
  })
  return {
    /** Below the project. */
    path: homePath(prefs, dashboard),
    /** The dashboard that opens, if it is one. */
    dashboard: prefs.home === 'dashboard' ? dashboard : null,
    /** Makes this dashboard the own one. With null that of the project counts again. */
    setDashboard: async (id: number | null) => {
      await choose.mutateAsync(id)
      if (id !== null && prefs.home !== 'dashboard') await change({ home: 'dashboard' })
    },
  }
}
