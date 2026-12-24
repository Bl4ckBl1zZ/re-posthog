import { useQuery } from '@tanstack/react-query'
import { Link, linkOptions, type LinkProps } from '@tanstack/react-router'
import { Copy, Hourglass, ListVideo, Pin, Play, Plus, Share2, Trash2, Watch as History } from 'lucide-react'
import { type ReactElement, useState } from 'react'

import { useCurrentProject, useMe } from '@/app/session'
import { Button, IconButton, LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { formatNumber } from '@/lib/format'
import { useShortcut } from '@/lib/shortcuts'

import { type BuiltIn, type BuiltInPlaylist, builtInQuery, type Playlist, playlistsQuery } from './api'
import { BUILT_IN_NAMES, filterCollections } from './collections'
import { resolveDate } from './filters'
import { isCollection } from './recording-actions'
import { ReplayTabs } from './tabs'
import { useCollectionActions } from './use-collections'

const ICONS: Record<BuiltIn, ReactElement> = {
  history: <History size={16} aria-hidden />,
  shared: <Share2 size={16} aria-hidden />,
  expiring: <Hourglass size={16} aria-hidden />,
}

interface Counted {
  recording_count: number
  watched_count?: number
}

const unwatched = ({ recording_count: all, watched_count: watched = 0 }: Counted) => Math.max(0, all - watched)

const countColumn = <Row extends Counted>(): Column<Row> => ({
  id: 'count',
  header: 'Count',
  align: 'right',
  sortValue: (row) => row.recording_count,
  cell: (row) => <span title={`${unwatched(row)} not watched`}>{formatNumber(row.recording_count)}</span>,
})

/** Collections of recordings. Saved filters are in the list of recordings. */
export function PlaylistsPage() {
  const { create } = useCollectionActions()
  useShortcut('n', 'New collection', () => create.mutate())
  return (
    <>
      <SceneHeader
        name="Collections"
        icon={<ListVideo size={18} />}
        actions={
          <Button size="sm" variant="primary" icon={<Plus size={14} aria-hidden />} loading={create.isPending} onClick={() => create.mutate()}>
            New collection
          </Button>
        }
      >
        <div className="max-w-xs">
          <ReplayTabs current="collections" />
        </div>
      </SceneHeader>
      <div className="flex flex-col gap-5">
        <BuiltInTable />
        <OwnTable />
      </div>
    </>
  )
}

/** Opens a collection at the first recording that I have not watched. */
function WatchNext({ row, link }: { row: Counted; link: Pick<LinkProps, 'to' | 'params'> }) {
  if (row.recording_count === 0) return <span className="text-muted">–</span>
  const left = unwatched(row)
  return (
    <LinkButton size="sm" icon={<Play size={12} aria-hidden />} {...link}>
      {left === 0 ? 'Watch again' : `Watch next (${formatNumber(left)})`}
    </LinkButton>
  )
}

function BuiltInTable() {
  const { team } = useCurrentProject()
  const lists = useQuery(builtInQuery(team.id))
  const link = ({ kind }: BuiltInPlaylist) => linkOptions({ to: '/project/$teamId/replay/collections/$kind', params: { teamId: team.id, kind } })
  return (
    <Panel title="Built-in" description="These keep themselves up to date." flush>
      <DataTable
        label="Built-in collections"
        rows={lists.data}
        rowKey={({ kind }) => kind}
        error={lists.error}
        onRetry={() => void lists.refetch()}
        columns={[
          { id: 'icon', header: 'Kind', hideHeader: true, width: '3rem', cell: ({ kind }) => <span className="text-muted">{ICONS[kind]}</span> },
          countColumn(),
          {
            id: 'name',
            header: 'Name',
            cell: (row) => (
              <span className="flex flex-col items-start">
                <Link {...link(row)} className="rounded-sm font-medium hover:text-accent">
                  {BUILT_IN_NAMES[row.kind].name}
                </Link>
                <span className="text-xs text-muted">{BUILT_IN_NAMES[row.kind].description}</span>
              </span>
            ),
          },
          { id: 'next', header: 'Watch next', align: 'right', cell: (row) => <WatchNext row={row} link={link(row)} /> },
        ]}
      />
    </Panel>
  )
}

const ANYBODY = 'anybody'

function OwnTable() {
  const { team } = useCurrentProject()
  const me = useMe()
  const playlists = useQuery(playlistsQuery(team.id))
  const { create, duplicate, pin, remove } = useCollectionActions()
  const [search, setSearch] = useState('')
  const [isPinned, setIsPinned] = useState(false)
  const [creator, setCreator] = useState(ANYBODY)
  const [dates, setDates] = useState<{ from: string | null; to: string | null }>({ from: null, to: null })
  const all = playlists.data?.filter(isCollection)
  const time = (date: string | null, isEnd: boolean) => {
    const at = Date.parse((date === null ? null : resolveDate(date, team.timezone, isEnd)) ?? '')
    return Number.isNaN(at) ? null : at
  }
  const rows =
    all &&
    filterCollections(all, {
      search,
      isPinned,
      creator: creator === ANYBODY ? null : creator,
      from: time(dates.from, false),
      to: time(dates.to, true),
    })
  const creators = new Map(all?.flatMap(({ created_by: id, created_by_name: name }) => (id === null ? [] : [[String(id), name ?? `User ${id}`] as const])))
  const link = ({ short_id }: Playlist) => linkOptions({ to: '/project/$teamId/replay/playlists/$playlistId', params: { teamId: team.id, playlistId: short_id } })
  return (
    <Panel
      title="Your collections"
      description="Made by your team. What is in a collection does not expire."
      flush
      actions={
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant={isPinned ? 'secondary' : 'ghost'} aria-pressed={isPinned} icon={<Pin size={14} aria-hidden />} onClick={() => setIsPinned(!isPinned)}>
            Pinned
          </Button>
          <DateRangePicker
            size="sm"
            label="Last changed"
            placeholder="Changed at any time"
            withTime={false}
            value={{ date_from: dates.from, date_to: dates.to }}
            onChange={({ date_from, date_to }) => setDates({ from: date_from === 'all' ? null : date_from, to: date_to })}
          />
          <Select
            inline
            aria-label="Created by"
            value={creator}
            options={[
              { value: ANYBODY, label: 'Any creator' },
              ...[...creators].map(([value, name]) => ({ value, label: name === me.name || name === me.email ? `${name} (you)` : name })),
            ]}
            onChange={setCreator}
          />
          <div className="w-52">
            <Input type="search" aria-label="Search for collections" placeholder="Search for collections" value={search} onValueChange={setSearch} />
          </div>
        </div>
      }
    >
      <DataTable
        label="Your collections"
        rows={rows}
        rowKey={({ short_id }) => short_id}
        error={playlists.error}
        onRetry={() => void playlists.refetch()}
        defaultSort={{ column: 'updated', descending: true }}
        rowMenu={(row) => [
          { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => duplicate.mutate(row) },
          { label: 'Delete collection', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => remove.mutate(row) },
        ]}
        columns={[
          {
            id: 'pin',
            header: 'Pinned',
            hideHeader: true,
            width: '3rem',
            cell: (row) => (
              <IconButton
                size="sm"
                label={`${row.pinned ? 'Unpin' : 'Pin'} ${row.name || 'the collection'}`}
                aria-pressed={row.pinned === true}
                icon={<Pin size={14} aria-hidden fill={row.pinned ? 'currentColor' : 'none'} />}
                onClick={() => pin.mutate(row)}
              />
            ),
          },
          countColumn<Playlist>(),
          {
            id: 'name',
            header: 'Name',
            sortValue: ({ name }) => name.toLowerCase(),
            cell: (row) => (
              <span className="flex flex-col items-start">
                <Link {...link(row)} className="rounded-sm font-medium wrap-anywhere hover:text-accent">
                  {row.name || 'Without name'}
                </Link>
                {row.description && <span className="line-clamp-1 text-xs text-muted">{row.description}</span>}
              </span>
            ),
          },
          { id: 'by', header: 'Created by', belowOnPhone: true, sortValue: (row) => row.created_by_name, cell: (row) => row.created_by_name ?? '–' },
          {
            id: 'updated',
            header: 'Last modified',
            belowOnPhone: true,
            sortValue: (row) => row.updated_at ?? row.created_at,
            cell: (row) => <TimeAgo value={row.updated_at ?? row.created_at} />,
          },
          { id: 'next', header: 'Watch next', align: 'right', cell: (row) => <WatchNext row={row} link={link(row)} /> },
        ]}
        empty={
          all?.length === 0 ? (
            <EmptyState
              icon={<ListVideo size={20} aria-hidden />}
              title="No collections yet"
              action={
                <Button icon={<Plus size={14} aria-hidden />} loading={create.isPending} onClick={() => create.mutate()}>
                  New collection
                </Button>
              }
            >
              Collect recordings that show the same thing, for your team or for later.
            </EmptyState>
          ) : (
            <EmptyState title="Nothing found" />
          )
        }
      />
    </Panel>
  )
}
