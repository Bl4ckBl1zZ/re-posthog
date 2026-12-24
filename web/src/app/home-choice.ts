import { useQuery } from '@tanstack/react-query'

import { homeQuery } from '@/features/dashboards/api'

import { homePath, usePrefs } from './prefs'
import { useTeamId } from './session'

/** The own start page of this person in this project. For the sidebar, and for "Set as your homepage" at a dashboard. */
export function useHomeChoice() {
  const teamId = useTeamId()
  const { prefs, change } = usePrefs()
  const own = prefs.dashboards[teamId]
  // Asked for only if it matters.
  const home = useQuery({ ...homeQuery(teamId), enabled: prefs.home === 'dashboard' && own === undefined })
  const path = homePath(prefs, teamId, home.data?.primary_dashboard)
  return {
    /** Below the project. */
    path,
    /** The dashboard that opens, if it is one. */
    dashboard: prefs.home === 'dashboard' ? (own ?? home.data?.primary_dashboard ?? null) : null,
    /** Makes this dashboard the own start page, or with null goes back to the usual one. */
    setDashboard: (id: number | null) => {
      const { [teamId]: _before, ...others } = prefs.dashboards
      return change(id === null ? { home: 'launchpad', dashboards: others } : { home: 'dashboard', dashboards: { ...others, [teamId]: id } })
    },
  }
}
