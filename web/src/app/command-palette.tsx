import { Dialog } from '@base-ui/react/dialog'
import { useQueries, useQuery } from '@tanstack/react-query'
import { Building2, CirclePlay, Filter, FolderOpen, LogOut, Moon, Search, Settings, Sun, SunMoon, UserRound } from 'lucide-react'
import { useState } from 'react'

import { type Page, projectPath, request } from '@/api/request'
import { Kbd } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { type Group, personChoicesQuery } from '@/features/persons/api'
import { groupName, pluralOf } from '@/features/persons/group-names'
import { membersQuery } from '@/features/settings/api'
import { showKeys } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { useSignOut } from './account-menu'
import { foldersQuery, recentQuery, searchAllQuery } from './api'
import { NEW_INSIGHTS, NEW_THINGS } from './create'
import { iconOf, kindOf, KINDS } from './kinds'
import { NAV_FOOTER, NAV_GROUPS, NAV_TOP, type NavItem } from './nav'
import { belowProject } from './place'
import { usePlaces } from './places'
import { type BoxGroup, type BoxItem, fits, SearchBox } from './search-box'
import { allows, onlyKind, readTyped, suggest } from './search-filter'
import { useCurrentProject, useMe } from './session'
import { SETTINGS } from './settings-index'
import { useStars } from './star'
import { setTheme } from './theme'

/** Hits of one kind among others. */
const FEW = 5
const MANY = 50
const RECENTS = 5

const FEATURES = [...NAV_TOP, ...NAV_GROUPS.flatMap((group) => group.features), ...NAV_FOOTER]

/** Finds any page, thing, person or setting by name, and does what has no page. Opens with Ctrl+K or Cmd+K. */
export default function CommandPalette({ onClose }: { onClose: () => void }) {
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-40 bg-black/40" />
        <Dialog.Popup className="fixed top-[12vh] left-1/2 z-40 w-[calc(100vw-2rem)] max-w-xl -translate-x-1/2 overflow-hidden rounded-lg border border-line bg-raised shadow-popup outline-none">
          <Dialog.Title className="sr-only">Search and commands</Dialog.Title>
          <Palette onClose={onClose} />
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  )
}

interface PaletteProps {
  onClose?: () => void
  /** On the home page: only the box, until something is typed. */
  isQuiet?: boolean
  placeholder?: string
  onType?: (typed: string) => void
}

/** The box itself, which is on the pages "Search" and "Home" as well. */
export function Palette({ onClose = () => undefined, isQuiet = false, placeholder, onType }: PaletteProps) {
  const { organization, team } = useCurrentProject()
  const { is_staff: isInstanceAdmin = false } = useMe()
  const [typed, setTyped] = useState('')
  const at = (path: string) => `/project/${team.id}/${path}`
  const now = readTyped(typed)
  const settled = useSettled(typed)
  const isEmpty = typed.trim() === ''

  const found = useFound(team.id, isEmpty ? '' : settled)
  const persons = usePersons(team.id, isEmpty ? '' : settled)
  const places = usePlaces()
  const leave = useSignOut()
  const stars = useStars()
  const recent = useQuery(recentQuery(team.id))
  const folders = useQuery({ ...foldersQuery(team.id), enabled: /(^|\s)-?(in|folder):/i.test(typed) })
  const members = useQuery({ ...membersQuery(organization.id), enabled: /(^|\s)-?(createdby|user|by):/i.test(typed), retry: false })

  const allowed = (item: NavItem) => !item.instanceAdmin || isInstanceAdmin
  const toItem = ({ label, to, icon, keywords = '' }: NavItem): BoxItem => ({
    value: `${to} ${label}`,
    label,
    keywords,
    icon,
    href: to.replace('$teamId', String(team.id)),
  })
  const pages = FEATURES.flatMap((feature) => feature.items.filter(allowed).map(toItem))
  // Those of the features, such as "New survey", say how it is called. What they leave out is added.
  const commands = FEATURES.flatMap((feature) => (feature.commands ?? []).filter(allowed).map(toItem)).filter(
    // One that is in the sidebar as well is a page already.
    ({ href, label }) => !pages.some((page) => page.href === href && page.label === label),
  )
  const isNew = ({ label }: BoxItem) => /^new /i.test(label)
  const creates = [
    ...commands.filter(isNew),
    ...[...NEW_THINGS, ...NEW_INSIGHTS]
      .filter(({ label }) => !commands.some((command) => command.label === label))
      .map(({ label, icon, path, keywords }): BoxItem => ({ value: `new ${path} ${label}`, label, icon, keywords, href: at(path) })),
  ]
  const settings = SETTINGS.map(
    ({ title, section, path, keywords }): BoxItem => ({
      value: `setting ${path}`,
      label: title,
      keywords: `settings ${keywords}`,
      icon: Settings,
      hint: `Settings, ${section}`,
      href: at(path),
    }),
  )
  const theme = (value: 'system' | 'light' | 'dark', label: string, icon: typeof Sun): BoxItem => ({
    value: `theme ${value}`,
    label,
    keywords: 'theme colour color mode appearance',
    icon,
    run: () => setTheme(value),
  })
  const suggestions: BoxItem[] = suggest(
    typed,
    folders.data ?? [],
    (members.data ?? []).map(({ user }) => user.name || user.email),
  ).map(({ text, hint, typed: next }) => ({ value: `filter ${text}`, label: text, hint, icon: Filter, typed: next }))
  const filterGroup: BoxGroup = { value: 'Filters', items: suggestions, found: true }

  const recents: BoxItem[] = (recent.data ?? []).slice(0, RECENTS).map(({ type, ref, name, href }) => ({
    value: `recent ${type} ${ref}`,
    label: name || 'Untitled',
    icon: iconOf(type),
    hint: kindOf(type)?.one,
    href: at(href),
  }))
  const starred: BoxItem[] = stars.items
    .filter(({ type }) => type !== 'folder')
    .map(({ type, ref, name, href }) => ({ value: `star ${type} ${ref}`, label: name, icon: iconOf(type), hint: kindOf(type)?.one, href: at(href) }))
  const actions: BoxGroup[] = [
    { value: 'Create new', items: creates },
    { value: 'Settings', items: [...commands.filter((item) => !isNew(item)), ...(isEmpty ? [] : settings)] },
    {
      value: 'Switch project',
      items: places.others.map(({ id, name, href }) => ({ value: `project ${id}`, label: name, keywords: `project switch ${id}`, icon: FolderOpen, href })),
    },
    {
      value: 'You',
      items: [
        theme('light', 'Light theme', Sun),
        theme('dark', 'Dark theme', Moon),
        theme('system', 'Theme of the system', SunMoon),
        { value: 'log out', label: 'Log out', keywords: 'sign out leave', icon: LogOut, run: () => leave.mutate(undefined) },
      ],
    },
  ]

  const words = now.text
  const begins = (item: BoxItem) => words !== '' && item.label.toLowerCase().startsWith(words.toLowerCase())
  const isFilterOpen = /(^|\s)-?[a-z]+:(?:"[^"]*|\S*)$/i.test(typed) && suggestions.length > 0
  const wantsPages = now.filter.entities?.split(',').includes('page') ?? false

  let groups: BoxGroup[]
  if (isEmpty) {
    groups = [{ value: 'Recents', items: recents }, { value: 'Starred', items: starred }, { value: 'Go to', items: pages }, ...actions]
  } else if (now.hasFilter || isFilterOpen) {
    groups = [
      ...(isFilterOpen ? [filterGroup] : []),
      ...found.groups(typed),
      ...persons.groups,
      ...(wantsPages ? [{ value: 'Go to', items: [...pages, ...commands, ...settings].filter((item) => words === '' || fits(item, words)), found: true }] : []),
    ]
  } else {
    groups = [
      { value: 'Go to', items: pages.filter(begins) },
      ...found.groups(typed),
      ...persons.groups,
      { value: 'More pages', items: pages.filter((item) => !begins(item)) },
      ...actions,
      filterGroup,
    ]
  }
  return (
    <SearchBox
      label="Search insights, dashboards, persons, pages and more"
      typed={typed}
      onType={(next) => {
        setTyped(next)
        onType?.(next)
      }}
      isQuiet={isQuiet}
      placeholder={placeholder}
      text={words}
      groups={groups}
      onRun={onClose}
      isSearching={!isEmpty && (found.isSearching || persons.isSearching || settled !== typed)}
      footer={<Footer />}
    />
  )
}

function Footer() {
  const [[mod = 'Ctrl'] = []] = showKeys('mod+enter')
  return (
    <div className="hidden flex-wrap items-center gap-x-4 gap-y-1 border-t border-line px-3 py-1.5 text-xs text-muted md:flex">
      <span className="flex items-center gap-1">
        <Kbd>Enter</Kbd> open
      </span>
      <span className="flex items-center gap-1">
        <Kbd>{mod}</Kbd>
        <Kbd>Enter</Kbd> open in a new tab
      </span>
      <span>
        Filters: <code>is:</code> <code>createdBy:</code> <code>in:</code> <code>name:</code>, and <code>-</code> to leave out
      </span>
    </div>
  )
}

/** What people have made in this project, by kind. */
function useFound(teamId: number, typed: string) {
  const { text, filter, hasFilter } = readTyped(typed)
  const kinds = filter.entities?.split(',').filter((type) => kindOf(type) !== undefined)
  const isOne = kinds?.length === 1
  // `is:person` asks for nothing that this search knows.
  const isWanted = (text !== '' || hasFilter) && kinds?.length !== 0
  const { data, isFetching } = useQuery({
    ...searchAllQuery(teamId, { ...filter, entities: kinds?.join(','), limit: isOne ? MANY : FEW }),
    enabled: isWanted,
  })
  const groups = (shown: string): BoxGroup[] => {
    if (!isWanted || !data) return []
    return KINDS.flatMap(({ type, many, icon, path, list }) => {
      const hits = data.results.filter((hit) => hit.type === type)
      if (hits.length === 0) return []
      const all = data.counts[type] ?? hits.length
      const items = hits.map(({ result_id, extra_fields: { key, name } }): BoxItem => ({
        value: `${type} ${result_id}`,
        label: key || name || 'Untitled',
        icon,
        ...(key && name && key !== name && { hint: name }),
        href: `/project/${teamId}/${path(encodeURIComponent(result_id), encodeURIComponent(name ?? ''))}`,
      }))
      if (!isOne && all > hits.length) {
        items.push({ value: `all ${type}`, label: `See all ${all} ${many.toLowerCase()}`, icon: Search, typed: `${onlyKind(shown, type)} ` })
      }
      if (isOne) items.push({ value: `list ${type}`, label: `View all ${many.toLowerCase()}`, icon: Search, href: `/project/${teamId}/${belowProject(list(text))}` })
      return [{ value: many, items, found: true }]
    })
  }
  return { groups, isSearching: isWanted && isFetching }
}

/** Persons by name, address or id, and groups. */
function usePersons(teamId: number, typed: string): { groups: BoxGroup[]; isSearching: boolean } {
  const read = readTyped(typed)
  const { text, filter, hasFilter } = read
  // They have no maker and no folder, so only `is:` goes together with them.
  const others = [filter.not_q, filter.created_by, filter.not_created_by, filter.folder, filter.not_folder, filter.name, filter.not_name]
  const isPossible = text.length > 1 && (!hasFilter || others.every((value) => value === undefined))
  const isPersonWanted = isPossible && allows(read, 'person')
  const isGroupWanted = isPossible && allows(read, 'group')
  const persons = useQuery({ ...personChoicesQuery(teamId, text), enabled: isPersonWanted })
  const types = useGroupTypes(teamId).data ?? []
  const groups = useQueries({
    queries: types.map(({ group_type_index }) => ({
      queryKey: ['groups', teamId, 'found', group_type_index, text],
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        request<Page<Group>>('GET', projectPath(teamId, 'groups/'), { query: { group_type_index, search: text, limit: FEW }, signal }),
      enabled: isGroupWanted,
      staleTime: 30_000,
    })),
  })
  const people = isPersonWanted ? (persons.data?.results ?? []) : []
  const found: BoxGroup[] = []
  if (people.length > 0) {
    const most = filter.entities === 'person' ? MANY : FEW
    found.push({
      value: 'Persons',
      found: true,
      items: [
        ...people.slice(0, most).map(({ uuid, name, distinct_ids }): BoxItem => ({
          value: `person ${uuid}`,
          label: name || distinct_ids[0] || uuid,
          icon: UserRound,
          ...(distinct_ids[0] !== undefined && distinct_ids[0] !== name && { hint: distinct_ids[0] }),
          href: `/project/${teamId}/persons/${uuid}`,
        })),
        ...(people.length > most
          ? [{ value: 'all persons', label: 'View all persons', icon: Search, href: `/project/${teamId}/persons?q=${encodeURIComponent(text)}` }]
          : []),
        // Looking at what somebody does is the usual next step.
        ...(people.length === 1 && people[0]
          ? [{ value: 'person replay', label: `Recordings of ${people[0].name || 'this person'}`, icon: CirclePlay, href: `/project/${teamId}/persons/${people[0].uuid}?tab=recordings` }]
          : []),
      ],
    })
  }
  groups.forEach(({ data }, index) => {
    const type = types[index]
    const hits = isGroupWanted ? (data?.results ?? []).slice(0, FEW) : []
    if (!type || hits.length === 0) return
    found.push({
      value: pluralOf(type),
      found: true,
      items: hits.map((group) => ({
        value: `group ${group.group_type_index} ${group.group_key}`,
        label: groupName(group),
        icon: Building2,
        hint: group.group_key,
        href: `/project/${teamId}/groups/${group.group_type_index}/${encodeURIComponent(group.group_key)}`,
      })),
    })
  })
  return { groups: found, isSearching: (isPersonWanted && persons.isFetching) || groups.some(({ isFetching }) => isFetching) }
}
