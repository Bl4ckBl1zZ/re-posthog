import { useQueries, useQueryClient } from '@tanstack/react-query'
import {
  ArrowDownWideNarrow,
  ChevronDown,
  ChevronRight,
  CirclePlay,
  Ellipsis,
  Eye,
  EyeOff,
  ListPlus,
  ListX,
  PanelLeftClose,
  Settings2,
  Trash2,
} from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { PickBox } from '@/components/switch'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { propertiesQuery, type Recording, removeManyFromPlaylist, type SessionProperties } from './api'
import { mark } from './cache'
import type { Fact } from './device'
import type { Order } from './filters'
import { CLOCK_LABELS } from './format'
import { CLOCKS, type Clock, setPreferences, usePreferences } from './preferences'
import type { Direction } from './queue'
import { CollectionsPopover, DeleteDialog } from './recording-actions'
import { RecordingRow } from './recording-row'

const ORDER_LABELS: Record<Order, string> = {
  start_time: 'Latest',
  activity_score: 'Activity',
  duration: 'Duration',
  active_seconds: 'Active time',
  console_error_count: 'Errors',
  click_count: 'Clicks',
  keypress_count: 'Keys',
}

export interface Sorting {
  order: Order
  direction: 'asc' | 'desc'
  onChange: (next: { order: Order; direction: 'asc' | 'desc' }) => void
}

export interface RecordingsBoxProps {
  label: string
  rows: Recording[] | undefined
  error?: Error | null
  onRetry?: () => void
  current: string | undefined
  onOpen: (id: string) => void
  nextId?: string | undefined
  sorting?: Sorting | undefined
  /** The choice of what is hidden only makes sense for a search. */
  canHide?: boolean
  more?: { hasMore: boolean; isLoading: boolean; error: Error | null; load: () => void } | undefined
  /** After the last one. */
  end?: ReactNode
  empty?: ReactNode
  onFact?: ((fact: Fact, value: string) => void) | undefined
  /** The collection that is shown. */
  collection?: { id: string; name: string } | undefined
  onCollapse?: (() => void) | undefined
  /** Ticks instead of the select mode, as when recordings are added to a collection. */
  picks?: { ids: ReadonlySet<string>; onChange: (ids: ReadonlySet<string>) => void } | undefined
}

const CHUNK = 50

/** Browser, system and more of all rows. They come a moment after the rows. */
function useProperties(teamId: number, ids: readonly string[]): Record<string, SessionProperties> {
  const chunks = useMemo(() => {
    const found: string[][] = []
    for (let start = 0; start < ids.length; start += CHUNK) found.push(ids.slice(start, start + CHUNK))
    return found
  }, [ids])
  const answers = useQueries({ queries: chunks.map((chunk) => propertiesQuery(teamId, chunk)) })
  return Object.assign({}, ...answers.map(({ data }) => data ?? {})) as Record<string, SessionProperties>
}

export function RecordingsBox(props: RecordingsBoxProps) {
  const { label, rows, error, onRetry, current, onOpen, nextId, sorting, canHide = false, more, end, empty, onFact, collection, onCollapse, picks } = props
  const teamId = useTeamId()
  const [isSelecting, setIsSelecting] = useState(false)
  const [own, setOwn] = useState<ReadonlySet<string>>(new Set())
  const last = useRef<string | null>(null)
  const [isLiveOpen, setIsLiveOpen] = useState(true)
  const ids = useMemo(() => rows?.map(({ id }) => id) ?? [], [rows])
  const properties = useProperties(teamId, ids)
  const hasBoxes = picks !== undefined || isSelecting
  const picked = picks?.ids ?? own
  const setPicked = picks?.onChange ?? setOwn
  const stop = () => {
    setIsSelecting(false)
    setOwn(new Set())
  }
  useEffect(() => {
    if (!isSelecting) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return
      setIsSelecting(false)
      setOwn(new Set())
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [isSelecting])
  const pick = (id: string, isRange: boolean) => {
    const next = new Set(picked)
    const from = last.current === null ? -1 : ids.indexOf(last.current)
    const to = ids.indexOf(id)
    if (isRange && from >= 0) for (const one of ids.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(one)
    else if (!next.delete(id)) next.add(id)
    last.current = id
    setPicked(next)
  }
  const row = (recording: Recording) => (
    <RecordingRow
      key={recording.id}
      recording={recording}
      properties={properties[recording.id]}
      order={sorting?.order ?? 'start_time'}
      isOpen={recording.id === current}
      isNext={recording.id === nextId}
      onOpen={() => onOpen(recording.id)}
      picked={picked.has(recording.id)}
      onPick={hasBoxes ? (isRange) => pick(recording.id, isRange) : undefined}
      onFact={onFact}
    />
  )
  const live = rows?.filter(({ ongoing }) => ongoing) ?? []
  const others = rows?.filter(({ ongoing }) => !ongoing) ?? []
  // Without a group, an open recording that goes on would leave its place in a collection.
  const hasGroup = live.length > 0 && collection === undefined
  return (
    <section aria-label={label} className="flex h-full min-h-0 flex-col overflow-hidden rounded-lg border border-line bg-surface">
      <div className="flex min-h-9 items-center gap-1 border-b border-line px-1.5">
        {isSelecting && !picks ? (
          <SelectBar ids={ids} picked={picked} setPicked={setPicked} collection={collection} rows={rows ?? []} onDone={stop} />
        ) : (
          <>
            {picks ? (
              <span className="px-1 text-muted">{picked.size} selected</span>
            ) : (
              <Button size="sm" variant="ghost" disabled={ids.length === 0} onClick={() => setIsSelecting(true)}>
                Select
              </Button>
            )}
            <span className="flex-1" />
            {sorting && <SortMenu sorting={sorting} canHide={canHide} />}
            <ListSettings />
            {onCollapse && <IconButton size="sm" label="Hide the list (T)" icon={<PanelLeftClose size={14} aria-hidden />} onClick={onCollapse} />}
          </>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto" tabIndex={0} role="region" aria-label={`${label}: rows`}>
        {error && !rows ? (
          <ErrorState error={error} {...(onRetry && { onRetry })} />
        ) : rows === undefined ? (
          <div role="status" className="flex flex-col gap-3 p-3">
            <span className="sr-only">Loading recordings…</span>
            {Array.from({ length: 6 }, (_, index) => (
              <Skeleton key={index} className="h-9 w-full" />
            ))}
          </div>
        ) : (
          <>
            {rows.length === 0 && (empty ?? <EmptyState icon={<CirclePlay size={20} aria-hidden />} title="No recordings" />)}
            {hasGroup && (
              <>
                <button
                  type="button"
                  aria-expanded={isLiveOpen}
                  onClick={() => setIsLiveOpen(!isLiveOpen)}
                  className="flex w-full items-center gap-1 border-b border-line bg-sunken px-2 py-1 text-left text-xs font-medium text-muted hover:text-text"
                >
                  {isLiveOpen ? <ChevronDown size={12} aria-hidden /> : <ChevronRight size={12} aria-hidden />}
                  Still recording <span className="tabular-nums">({live.length})</span>
                </button>
                {isLiveOpen && <ul aria-label="Still recording">{live.map(row)}</ul>}
              </>
            )}
            <ul aria-label={label}>{(hasGroup ? others : rows).map(row)}</ul>
            {rows.length > 0 && more?.error && <ErrorState error={more.error} onRetry={more.load} />}
            {more?.hasMore ? (
              <LoadMore isLoading={more.isLoading} load={more.load} />
            ) : (
              rows.length > 0 && (
                <div className="flex flex-col items-center gap-2 px-3 py-4 text-center text-xs text-muted">
                  No more results
                  {end}
                </div>
              )
            )}
          </>
        )}
      </div>
    </section>
  )
}

/** The next page comes when the end of the list is seen. The button is for who has no wheel. */
function LoadMore({ isLoading, load }: { isLoading: boolean; load: () => void }) {
  const place = useRef<HTMLDivElement>(null)
  const latest = useRef({ isLoading, load })
  useEffect(() => {
    latest.current = { isLoading, load }
  })
  useEffect(() => {
    if (!place.current || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver((entries) => {
      if (entries.some(({ isIntersecting }) => isIntersecting) && !latest.current.isLoading) latest.current.load()
    })
    observer.observe(place.current)
    return () => observer.disconnect()
  }, [])
  return (
    <div ref={place} className="flex justify-center p-3">
      <Button size="sm" loading={isLoading} onClick={load}>
        Load more
      </Button>
    </div>
  )
}

function SortMenu({ sorting: { order, direction, onChange }, canHide }: { sorting: Sorting; canHide: boolean }) {
  const { hideViewed } = usePreferences()
  const isTime = order === 'start_time'
  return (
    <Menu
      align="end"
      trigger={
        <Button size="sm" variant="ghost" icon={<ArrowDownWideNarrow size={14} aria-hidden />}>
          <span className="sr-only">Sort and show: </span>
          {ORDER_LABELS[order]}
          {hideViewed && canHide && <EyeOff size={12} aria-label="Hides what was watched" />}
        </Button>
      }
    >
      <MenuChoice
        label="Sort by"
        value={order}
        options={Object.entries(ORDER_LABELS).map(([value, text]) => ({ value, label: text }))}
        onChange={(next) => onChange({ order: next as Order, direction: 'desc' })}
      />
      <MenuSeparator />
      <MenuChoice
        label="Direction"
        value={direction}
        options={[
          { value: 'desc', label: isTime ? 'Newest first' : 'Highest first' },
          { value: 'asc', label: isTime ? 'Oldest first' : 'Lowest first' },
        ]}
        onChange={(next) => onChange({ order, direction: next === 'asc' ? 'asc' : 'desc' })}
      />
      {canHide && (
        <>
          <MenuSeparator />
          <MenuChoice
            label="Show"
            value={hideViewed ?? 'all'}
            options={[
              { value: 'all', label: 'All recordings' },
              { value: 'mine', label: 'Hide my viewed' },
              { value: 'anybody', label: 'Hide all viewed' },
            ]}
            onChange={(next) => setPreferences({ hideViewed: next === 'mine' || next === 'anybody' ? next : null })}
          />
        </>
      )}
    </Menu>
  )
}

function ListSettings() {
  const { listClock, autoplay } = usePreferences()
  return (
    <Menu align="end" trigger={<IconButton size="sm" label="Settings of the list" icon={<Settings2 size={14} aria-hidden />} />}>
      <MenuChoice
        label="Timestamps"
        value={listClock}
        options={CLOCKS.map((value) => ({ value, label: CLOCK_LABELS[value] }))}
        onChange={(next) => setPreferences({ listClock: next as Clock })}
      />
      <MenuSeparator />
      <MenuChoice
        label="Autoplay"
        value={autoplay ?? 'off'}
        options={[
          { value: 'off', label: 'Off' },
          { value: 'newer', label: 'Newer recordings' },
          { value: 'older', label: 'Older recordings' },
        ]}
        onChange={(next) => setPreferences({ autoplay: next === 'off' ? null : (next as Direction) })}
      />
    </Menu>
  )
}

interface SelectBarProps {
  ids: string[]
  rows: Recording[]
  picked: ReadonlySet<string>
  setPicked: (ids: ReadonlySet<string>) => void
  collection: RecordingsBoxProps['collection']
  onDone: () => void
}

/** What is done with several recordings. */
function SelectBar({ ids, rows, picked, setPicked, collection, onDone }: SelectBarProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const [isDeleting, setIsDeleting] = useState(false)
  const chosen = ids.filter((id) => picked.has(id))
  const isAll = ids.length > 0 && chosen.length === ids.length
  const none = chosen.length === 0
  const view = useMutation({
    mutationFn: async (viewed: boolean) => {
      // Only those that change, so that undoing it is exact.
      const changing = rows.filter((row) => picked.has(row.id) && (row.viewed ?? false) !== viewed).map(({ id }) => id)
      if (changing.length > 0) await mark(queryClient, teamId, changing, viewed)
      return changing
    },
    onSuccess: (changed, viewed) => {
      onDone()
      const title = `${plural(changed.length, 'recording')} marked as ${viewed ? 'watched' : 'not watched'}`
      if (changed.length === 0) toast.success(title)
      else toast.undo(title, () => mark(queryClient, teamId, changed, !viewed))
    },
    onError: (error) => toast.error('Could not mark the recordings', error.message),
  })
  const remove = useMutation({
    mutationFn: () => removeManyFromPlaylist(teamId, collection?.id ?? '', chosen),
    onSuccess: async ({ changed_count }) => {
      await queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
      onDone()
      toast.success(`${plural(changed_count, 'recording')} removed from ${collection?.name || 'the collection'}`)
    },
    onError: (error) => toast.error('Could not remove the recordings', error.message),
  })
  return (
    <>
      <span className="px-1">
        <PickBox label="Select all" checked={isAll} onChange={() => setPicked(new Set(isAll ? [] : ids))} />
      </span>
      <span className="truncate text-xs text-muted">{chosen.length} selected</span>
      <span className="flex-1" />
      <CollectionsPopover
        ids={chosen}
        onDone={onDone}
        trigger={<IconButton size="sm" label="Add to collection" disabled={none} icon={<ListPlus size={14} aria-hidden />} />}
      />
      <IconButton size="sm" label="Mark as watched" disabled={none} loading={view.isPending} icon={<Eye size={14} aria-hidden />} onClick={() => view.mutate(true)} />
      <IconButton size="sm" label="Delete" disabled={none} icon={<Trash2 size={14} aria-hidden />} onClick={() => setIsDeleting(true)} />
      <Menu align="end" trigger={<IconButton size="sm" label="More for the selected" disabled={none} icon={<Ellipsis size={14} aria-hidden />} />}>
        <MenuItem icon={<EyeOff size={14} aria-hidden />} onSelect={() => view.mutate(false)}>
          Mark as not watched
        </MenuItem>
        {collection && (
          <MenuItem icon={<ListX size={14} aria-hidden />} onSelect={() => remove.mutate()}>
            Remove from this collection
          </MenuItem>
        )}
      </Menu>
      <Button size="sm" variant="ghost" onClick={onDone}>
        Done
      </Button>
      <DeleteDialog ids={chosen} open={isDeleting} onOpenChange={setIsDeleting} onDeleted={onDone} />
    </>
  )
}
