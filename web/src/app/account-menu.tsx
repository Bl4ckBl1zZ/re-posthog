import { queryOptions, useQuery } from '@tanstack/react-query'
import {
  Check,
  ChevronsUpDown,
  KeyRound,
  LayoutGrid,
  LogOut,
  Mail,
  MailX,
  Plus,
  Search,
  Server,
  Settings,
  SunMoon,
  UserPlus,
  UserRound,
  Users,
} from 'lucide-react'

import { api, unwrap } from '@/api/client'
import { useMutation } from '@/api/mutation'
import { PLACES_CREDIT } from '@/charts/ui/PlacesCredit'
import { Menu, MenuAnchor, MenuChoice, type MenuEntry, MenuItems, MenuMore, MenuSeparator } from '@/components/menu'
import { toast } from '@/components/toast'
import { displayName, signOut } from '@/features/auth/api'
import { Logo } from '@/features/settings/picture'
import { cx } from '@/lib/cx'

import { keepNext } from './next'
import { openInFrame } from './open'
import { byTag, type Place, useOrganizations, usePlaces } from './places'
import { useCurrentProject, useMe } from './session'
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

export function Version() {
  const version = useQuery(versionQuery)
  if (!version.data) return null
  const { version: number, commit } = version.data
  return (
    <>
      <p className="px-2 pt-1 text-xs text-muted">
        Version {number}
        {commit !== 'unknown' && ` (${commit.slice(0, 8)})`}
      </p>
      {/* On every page, since any of them can show properties of an event with its place. */}
      <MenuAnchor href={PLACES_CREDIT.href}>{PLACES_CREDIT.text}</MenuAnchor>
    </>
  )
}

/** More are found faster by typing. */
const MOST_SHOWN = 12
const tick = (current: boolean) =>
  current ? <Check size={14} className="shrink-0 text-accent" aria-label="In use" /> : <span aria-hidden className="w-3.5 shrink-0" />

const placeEntry = ({ name, href, current }: Place): MenuEntry => ({
  label: <span className="min-w-0 truncate">{name}</span>,
  icon: tick(current),
  href,
})

/** With its logo, to find it at a glance. */
const projectEntry = (place: Place): MenuEntry => ({
  label: <span className="min-w-0 truncate">{place.name}</span>,
  icon: (
    <>
      {tick(place.current)}
      <Logo kind="project" id={place.id} name={place.name} picture={place.picture} size="sm" />
    </>
  ),
  href: place.href,
})

/** The first of them, below the names of their tags if there are any. */
function projectEntries(projects: readonly Place[]): MenuEntry[] {
  let left = MOST_SHOWN
  return byTag(projects).flatMap(({ tag, places }): MenuEntry[] => {
    const shown = places.slice(0, left)
    left -= shown.length
    if (shown.length === 0) return []
    return [tag !== undefined && <GroupLabel>{tag}</GroupLabel>, ...shown.map(projectEntry)]
  })
}

function GroupLabel({ children }: { children: string }) {
  return <p className="px-2 pt-2 pb-1 text-xs font-medium text-muted">{children}</p>
}

/** Opens it from the keyboard. There are two buttons, one of them for phones. */
export function openAccountMenu() {
  const buttons = [...document.querySelectorAll<HTMLElement>('[data-account-menu]')]
  const shown = buttons.find((button) => button.offsetParent !== null) ?? buttons[0]
  shown?.click()
}

/** Everything about project, organisation and account, at the top left. `isSmall` has only the letters of the project. */
export function AccountMenu({ isSmall = false }: { isSmall?: boolean }) {
  const me = useMe()
  const { organization, project, team, canInvite, isProjectAdmin, canCreateProjects } = useCurrentProject()
  const { environments, projects } = usePlaces()
  const { organizations, invites, change, accept, decline } = useOrganizations()
  const theme = useTheme()
  const leave = useSignOut()
  const page = (path: string) => `/project/${team.id}/${path}`
  const name = (text: string) => <span className="min-w-0 truncate">{text}</span>

  return (
    <Menu
      trigger={
        <button
          type="button"
          data-account-menu
          className={cx(
            'relative flex h-10 min-w-0 items-center gap-2 rounded-md text-left hover:bg-sunken data-popup-open:bg-sunken',
            isSmall ? 'w-8 justify-center' : 'w-full px-1.5',
          )}
        >
          <Logo kind="project" id={project.id} name={project.name} picture={project.picture} />
          <span className={isSmall ? 'sr-only' : 'flex min-w-0 flex-1 flex-col leading-tight'}>
            <span className="truncate font-semibold">{project.name}</span>
            <span className="truncate text-xs text-muted">{environments.length > 0 ? team.name : organization.name}</span>
          </span>
          <span className="sr-only">Account. Change project{invites.length > 0 && '. You have an invite'}</span>
          {invites.length > 0 && <span aria-hidden className="absolute top-1 left-7 size-2 rounded-full bg-danger" />}
          {!isSmall && <ChevronsUpDown size={14} className="shrink-0 text-muted" aria-hidden />}
        </button>
      }
    >
      <GroupLabel>Project</GroupLabel>
      {environments.length > 0 && (
        <MenuMore label={name(team.name)} icon={<LayoutGrid size={14} aria-hidden />}>
          <MenuItems
            items={[
              ...environments.map(placeEntry),
              isProjectAdmin && {
                label: 'New environment',
                icon: <Plus size={14} aria-hidden />,
                separator: true,
                onSelect: () => openInFrame('new-environment'),
              },
            ]}
          />
        </MenuMore>
      )}
      <MenuMore label={name(project.name)} icon={<Logo kind="project" id={project.id} name={project.name} picture={project.picture} size="sm" />}>
        <MenuItems
          items={[
            ...projectEntries(projects),
            projects.length > MOST_SHOWN && {
              label: `All ${projects.length} projects`,
              icon: <Search size={14} aria-hidden />,
              separator: true,
              onSelect: () => openInFrame('projects'),
            },
            canCreateProjects && { label: 'New project', icon: <Plus size={14} aria-hidden />, separator: true, onSelect: () => openInFrame('new-project') },
            isProjectAdmin &&
              environments.length === 0 && {
                label: 'New environment',
                icon: <Plus size={14} aria-hidden />,
                onSelect: () => openInFrame('new-environment'),
              },
          ]}
        />
      </MenuMore>
      <MenuItems
        items={[
          { label: 'Project settings', icon: <Settings size={14} aria-hidden />, href: page('settings/project') },
          { label: 'Who has access', icon: <Users size={14} aria-hidden />, onSelect: () => openInFrame('access') },
        ]}
      />
      <MenuSeparator />
      <GroupLabel>Organisation</GroupLabel>
      <MenuMore
        label={
          <>
            {name(organization.name)}
            {invites.length > 0 && <span role="img" aria-label="with an invite" className="size-2 shrink-0 rounded-full bg-danger" />}
          </>
        }
        icon={<Logo kind="organization" id={organization.id} name={organization.name} picture={organization.picture} size="sm" />}
      >
        <MenuItems
          items={[
            ...organizations.slice(0, MOST_SHOWN).map((item): MenuEntry => ({
              label: name(item.name),
              icon: tick(item.current),
              onSelect: () => change(item.id),
            })),
            organizations.length > MOST_SHOWN && {
              label: `All ${organizations.length} organisations`,
              icon: <Search size={14} aria-hidden />,
              separator: true,
              onSelect: () => openInFrame('organisations'),
            },
            ...invites.flatMap((invite, index): MenuEntry[] => [
              {
                label: name(`Join ${invite.organization_name}`),
                icon: <Mail size={14} aria-hidden />,
                separator: index === 0,
                onSelect: () => accept(invite),
              },
              {
                label: name(`Decline ${invite.organization_name}`),
                icon: <MailX size={14} aria-hidden />,
                onSelect: () => decline(invite),
              },
            ]),
            me.can_create_organizations && {
              label: 'New organisation',
              icon: <Plus size={14} aria-hidden />,
              separator: true,
              onSelect: () => openInFrame('new-organisation'),
            },
          ]}
        />
      </MenuMore>
      <MenuItems
        items={[
          canInvite && { label: 'Invite members', icon: <UserPlus size={14} aria-hidden />, onSelect: () => openInFrame('invite') },
          { label: 'Organisation settings', icon: <Settings size={14} aria-hidden />, href: page('settings/organization') },
          me.is_staff && { label: 'Instance', icon: <Server size={14} aria-hidden />, href: page('instance') },
        ]}
      />
      <MenuSeparator />
      <GroupLabel>Account</GroupLabel>
      <p className="truncate px-2 pb-1 text-xs text-muted">
        {displayName(me)}
        {me.name && `, ${me.email}`}
      </p>
      <MenuItems
        items={[
          { label: 'Your account', icon: <UserRound size={14} aria-hidden />, href: page('settings/account') },
          { label: 'Notifications', icon: <Mail size={14} aria-hidden />, href: page('settings/notifications') },
          { label: 'Personal API keys', icon: <KeyRound size={14} aria-hidden />, href: page('settings/api-keys') },
        ]}
      />
      <MenuMore label="Theme" icon={<SunMoon size={14} aria-hidden />}>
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
      </MenuMore>
      <MenuItems
        items={[{ label: 'Sign out', icon: <LogOut size={14} aria-hidden />, separator: true, onSelect: () => leave.mutate(undefined) }]}
      />
      <Version />
    </Menu>
  )
}
