import { useQuery } from '@tanstack/react-query'
import { useRouterState } from '@tanstack/react-router'
import { ArrowDown, ArrowUp, CirclePlay, FolderOpen, FolderInput, LayoutDashboard, ListVideo, Pin, Plus, StarOff } from 'lucide-react'
import { useState } from 'react'

import { type MenuEntry, MenuItems, MenuSeparator } from '@/components/menu'
import { homeQuery } from '@/features/dashboards/api'
import { playlistsQuery } from '@/features/replay/api'

import type { StarredItem } from './api'
import { NEW_INSIGHTS } from './create'
import { showFolder } from './files-state'
import { MoveToFolder } from './folders'
import { FOLDER_KINDS } from './kinds'
import { belowProject, inProject } from './place'
import { lookOf, productOf } from './products'
import { useTeamId } from './session'
import { linkEntries, SideRow } from './side-row'
import { useStars } from './star'

/** Whether an address belongs to a starred thing. A page also has those inside of it, unless one of them has its own star. */
function isAt(path: string, star: StarredItem, all: readonly StarredItem[]) {
  const [here = ''] = path.split(/[?#]/)
  if (star.type !== 'page') return star.href !== '' && star.href.split(/[?#]/)[0] === here && !star.href.includes('?')
  if (all.some((other) => other.type !== 'page' && isAt(path, other, []))) return false
  const product = productOf(here)
  return product !== undefined && productOf(star.href) === product
}

/** What this person has starred, in their own order. Can be dragged, or moved with Alt and the arrow keys. */
export function StarredList({ onlyFolders = false }: { onlyFolders?: boolean }) {
  const teamId = useTeamId()
  const path = useRouterState({ select: (state) => belowProject(state.location.pathname) })
  const { items, order, remove, isLoading, error } = useStars()
  // The order while something is dragged. Saved when it is let go.
  const [dragged, setDragged] = useState<{ id: number; ids: number[] } | null>(null)
  const [moving, setMoving] = useState<StarredItem | null>(null)

  if (error) return <p className="px-2 py-1 text-xs text-muted">Your starred items could not be loaded.</p>
  const shown = dragged ? dragged.ids.flatMap((id) => items.find((item) => item.id === id) ?? []) : items
  if (items.length === 0) {
    return isLoading ? null : <p className="px-2 py-1 text-xs text-muted">Star a page or any {onlyFolders ? 'file' : 'insight, dashboard or flag'} to keep it here.</p>
  }
  const move = (id: number, step: number) => {
    const ids = items.map((item) => item.id)
    const from = ids.indexOf(id)
    const to = from + step
    if (from === -1 || to < 0 || to >= ids.length) return
    order(ids.toSpliced(from, 1).toSpliced(to, 0, id))
  }
  return (
    <>
      <ul aria-label="Starred" className="flex flex-col gap-px">
        {shown.map((star, index) => {
          const { name, icon } = lookOf(star)
          const href = inProject(teamId, star.href)
          const isFolder = star.type === 'folder'
          return (
            <SideRow
              key={star.id}
              icon={icon}
              label={name}
              isCurrent={isAt(path, star, items)}
              {...(isFolder ? { onPress: () => showFolder(star.ref) } : { href })}
              draggable
              onDragStart={(event) => {
                event.dataTransfer.effectAllowed = 'move'
                event.dataTransfer.setData('text/plain', name)
                setDragged({ id: star.id, ids: items.map((item) => item.id) })
              }}
              onDragOver={(event) => {
                if (!dragged) return
                event.preventDefault()
                const from = dragged.ids.indexOf(dragged.id)
                if (from !== index) setDragged({ ...dragged, ids: dragged.ids.toSpliced(from, 1).toSpliced(index, 0, dragged.id) })
              }}
              onDrop={(event) => event.preventDefault()}
              onDragEnd={(event) => {
                // Escape, or let go outside of the list.
                if (dragged && event.dataTransfer.dropEffect !== 'none') order(dragged.ids)
                setDragged(null)
              }}
              onKeyDown={(event) => {
                if (!event.altKey || (event.key !== 'ArrowUp' && event.key !== 'ArrowDown')) return
                event.preventDefault()
                move(star.id, event.key === 'ArrowUp' ? -1 : 1)
              }}
              className={dragged?.id === star.id ? 'opacity-50' : undefined}
              menu={[
                <MenuOfPage key="page" star={star} />,
                ...(isFolder
                  ? [{ label: 'Open in project tree', icon: <FolderOpen size={14} aria-hidden />, onSelect: () => showFolder(star.ref) }]
                  : linkEntries(href)),
                FOLDER_KINDS.some(({ type }) => type === star.type) && {
                  label: 'Move to…',
                  icon: <FolderInput size={14} aria-hidden />,
                  onSelect: () => setMoving(star),
                },
                index > 0 && { label: 'Move up', icon: <ArrowUp size={14} aria-hidden />, separator: true, keys: ['Alt', '↑'], onSelect: () => move(star.id, -1) },
                index < items.length - 1 && {
                  label: 'Move down',
                  icon: <ArrowDown size={14} aria-hidden />,
                  separator: index === 0,
                  keys: ['Alt', '↓'],
                  onSelect: () => move(star.id, 1),
                },
                { label: 'Remove from starred', icon: <StarOff size={14} aria-hidden />, separator: true, onSelect: () => remove(star) },
              ]}
            />
          )
        })}
      </ul>
      {moving && <MoveToFolder type={moving.type} ref={moving.ref} open onClose={() => setMoving(null)} />}
    </>
  )
}

/** The entries that only some pages have. An element of its own, so that they load with the menu and not before. */
function MenuOfPage({ star }: { star: StarredItem }) {
  if (star.type !== 'page') return null
  if (star.ref === 'dashboard') return <DashboardEntries />
  if (star.ref === 'replay') return <ReplayEntries />
  if (star.ref === 'insights') return <InsightEntries />
  return null
}

function DashboardEntries() {
  const teamId = useTeamId()
  const { data, error } = useQuery(homeQuery(teamId))
  const pinned = data?.dashboards.filter((dashboard) => dashboard.pinned) ?? []
  const at = (path: string) => inProject(teamId, path)
  return (
    <Entries
      items={[
        { label: 'New dashboard', icon: <Plus size={14} aria-hidden />, href: at('dashboard?new=true') },
        {
          label: 'Pinned dashboards',
          icon: <Pin size={14} aria-hidden />,
          items:
            pinned.length > 0
              ? pinned.map(({ id, name }) => ({ label: name || 'Untitled', icon: <LayoutDashboard size={14} aria-hidden />, href: at(`dashboard/${id}`) }))
              : [{ label: error ? 'They could not be loaded' : data ? 'No pinned dashboards' : 'Loading…', disabled: true }],
        },
      ]}
    />
  )
}

function ReplayEntries() {
  const teamId = useTeamId()
  const { data, error } = useQuery(playlistsQuery(teamId))
  const at = (path: string) => inProject(teamId, path)
  return (
    <Entries
      items={[
        { label: 'All recordings', icon: <CirclePlay size={14} aria-hidden />, href: at('replay') },
        {
          label: 'Collections and saved filters',
          icon: <ListVideo size={14} aria-hidden />,
          items: [
            ...(data ?? []).slice(0, 20).map(({ short_id, name }) => ({ label: name || 'Untitled', href: at(`replay/playlists/${short_id}`) })),
            data?.length === 0 && { label: 'None yet', disabled: true },
            !data && { label: error ? 'They could not be loaded' : 'Loading…', disabled: true },
            { label: 'All collections', separator: true, href: at('replay/playlists') },
          ],
        },
      ]}
    />
  )
}

function InsightEntries() {
  const teamId = useTeamId()
  return (
    <Entries
      items={[
        {
          label: 'New insight',
          icon: <Plus size={14} aria-hidden />,
          items: NEW_INSIGHTS.map(({ label, icon: Icon, path }) => ({ label, icon: <Icon size={14} aria-hidden />, href: inProject(teamId, path) })),
        },
      ]}
    />
  )
}

function Entries({ items }: { items: MenuEntry[] }) {
  return (
    <>
      <MenuItems items={items} />
      <MenuSeparator />
    </>
  )
}
