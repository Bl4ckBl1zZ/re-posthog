import { queryOptions, useQuery } from '@tanstack/react-query'
import { ChevronsUpDown, LogOut, UserRound } from 'lucide-react'

import { api, unwrap } from '@/api/client'
import { useMutation } from '@/api/mutation'
import { PlacesCredit } from '@/charts/ui/PlacesCredit'
import { Menu, MenuChoice, MenuItem, MenuLink, MenuSeparator } from '@/components/menu'
import { toast } from '@/components/toast'
import { displayName, signOut } from '@/features/auth/api'

import { keepNext } from './next'
import { useMe, useTeamId } from './session'
import { setTheme, type Theme, useTheme } from './theme'

const versionQuery = queryOptions({
  queryKey: ['version'],
  queryFn: ({ signal }) => unwrap(api.GET('/_health', { signal })),
  staleTime: Infinity,
})

/** Drops everything that was loaded, so nothing of this person stays in memory. Takes the page for after signing in again. */
export function useSignOut() {
  return useMutation({
    mutationFn: (_next: string | undefined) => signOut(),
    onSuccess: (_, next) => {
      // The Back button may show this page for a moment before it loads again. Not hidden before it
      // goes away: someone with unsaved edits can still decide to stay.
      window.addEventListener('pagehide', () => (document.body.hidden = true), { once: true })
      keepNext(next)
      window.location.assign('/login')
    },
    onError: (error) => toast.error('Could not sign out', error.message),
  })
}

function Version() {
  const version = useQuery(versionQuery)
  if (!version.data) return null
  const { version: number, commit } = version.data
  return (
    <p className="px-2 py-1 text-xs text-muted">
      Version {number}
      {commit !== 'unknown' && ` (${commit.slice(0, 8)})`}
      {/* On every page, since any of them can show properties of an event with its place. */}
      <br />
      <PlacesCredit />
    </p>
  )
}

export function AccountMenu() {
  const me = useMe()
  const teamId = useTeamId()
  const theme = useTheme()
  const leave = useSignOut()
  return (
    <Menu
      side="top"
      trigger={
        <button
          type="button"
          className="flex h-8 w-full min-w-0 items-center gap-2 rounded-md px-2 text-left hover:bg-sunken data-popup-open:bg-sunken pointer-coarse:h-10"
        >
          <UserRound size={15} className="shrink-0 text-muted" aria-hidden />
          <span className="sr-only">Account: </span>
          <span className="min-w-0 flex-1 truncate">{displayName(me)}</span>
          <ChevronsUpDown size={14} className="shrink-0 text-muted" aria-hidden />
        </button>
      }
    >
      <p className="truncate px-2 py-1 text-xs text-muted">{me.email}</p>
      <MenuLink link={{ to: '/project/$teamId/settings/account', params: { teamId } }}>Your account</MenuLink>
      <MenuLink link={{ to: '/project/$teamId/settings/api-keys', params: { teamId } }}>Personal API keys</MenuLink>
      <MenuSeparator />
      <MenuChoice
        label="Theme"
        value={theme}
        options={[
          { value: 'system', label: 'Same as system' },
          { value: 'light', label: 'Light' },
          { value: 'dark', label: 'Dark' },
        ]}
        onChange={(next) => setTheme(next as Theme)}
      />
      <MenuSeparator />
      <MenuItem icon={<LogOut size={14} aria-hidden />} onSelect={() => leave.mutate(undefined)}>
        Sign out
      </MenuItem>
      <Version />
    </Menu>
  )
}
