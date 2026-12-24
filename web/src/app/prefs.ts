import { useQueryClient } from '@tanstack/react-query'

import { api, unwrap } from '@/api/client'
import { toast } from '@/components/toast'
import { type Me, meQuery } from '@/features/auth/api'

import { useMe } from './session'

/** The page behind "Home". */
export type HomeChoice = 'launchpad' | 'search' | 'dashboard'

/** How somebody has arranged the frame. The server keeps it with the person, so it is the same in every browser. */
export interface Prefs {
  home: HomeChoice
  /** For `dashboard`: the own one in each environment. Without it, the one that the project shows on its home page. */
  dashboards: Record<string, number>
  /** Stars a product when this person first opens it. */
  autoStar: boolean
  /** Products that were starred that way, so that one that was taken out does not come back. */
  seen: string[]
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

/** From the settings of a person. Whatever is not understood counts as not chosen. */
export function readPrefs(me: Pick<Me, 'settings'> | undefined): Prefs {
  const stored = (me?.settings as Record<string, unknown> | undefined)?.sidebar
  const { home, dashboards, autoStar, seen } = isObject(stored) ? stored : {}
  return {
    home: home === 'search' || home === 'dashboard' ? home : 'launchpad',
    dashboards: isObject(dashboards)
      ? Object.fromEntries(Object.entries(dashboards).filter((pair): pair is [string, number] => typeof pair[1] === 'number'))
      : {},
    autoStar: autoStar === true,
    seen: Array.isArray(seen) ? seen.filter((path) => typeof path === 'string') : [],
  }
}

/** Changes a part of the settings of this person. Shown at once, and put back if the server says no. */
export function useSaveSettings() {
  const client = useQueryClient()
  return async (key: string, value: unknown) => {
    await client.cancelQueries({ queryKey: meQuery.queryKey })
    const show = (next: unknown) =>
      client.setQueryData(meQuery.queryKey, (me: Me | undefined) => me && { ...me, settings: { ...me.settings, [key]: next } })
    const before = (client.getQueryData(meQuery.queryKey)?.settings as Record<string, unknown> | undefined)?.[key]
    show(value)
    try {
      await unwrap(api.PATCH('/api/users/{user}/', { params: { path: { user: '@me' } }, body: { settings: { [key]: value } as never } }))
    } catch (error) {
      show(before)
      toast.error('This could not be saved', error instanceof Error ? error.message : undefined)
      throw error
    }
  }
}

export function usePrefs() {
  const prefs = readPrefs(useMe())
  const save = useSaveSettings()
  return {
    prefs,
    /** The answer only says when it is done: errors are shown already. */
    change: (part: Partial<Prefs>): Promise<void> => save('sidebar', { ...prefs, ...part }).catch(() => undefined),
  }
}

/** The start page below the project. `shared` is the dashboard that the project shows on its home page. */
export function homePath(prefs: Prefs, teamId: number, shared: number | null | undefined): string {
  if (prefs.home === 'search') return 'search'
  const own = prefs.dashboards[teamId] ?? shared
  return prefs.home === 'dashboard' && own ? `dashboard/${own}` : 'home'
}
