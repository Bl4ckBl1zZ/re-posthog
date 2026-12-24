import { Dialog as Base } from '@base-ui/react/dialog'
import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Navigate, useNavigate } from '@tanstack/react-router'
import { CirclePlay, Copy, ListFilter, ListVideo, Pin, Plus, Trash2, X } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { FolderOf } from '@/app/folders'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Button, IconButton, LinkButton } from '@/components/button'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import {
  addManyToPlaylist,
  BUILT_IN,
  builtInRecordingsQuery,
  type Playlist,
  playlistQuery,
  playlistRecordingsQuery,
  type Recording,
  updatePlaylist,
} from './api'
import { BUILT_IN_NAMES, firstUnwatched } from './collections'
import type { Filters } from './filters'
import { usePreferences } from './preferences'
import { nextOf } from './queue'
import { nameOf } from './recording-row'
import { RecordingView } from './recording-view'
import { RecordingsBox } from './recordings-box'
import { savedFilterOf } from './saved'
import { MissingNote } from './saved-filters'
import { COLLECTIONS_MEMORY } from './tabs'
import { useCollectionActions } from './use-collections'
import { Watch } from './watch'
import { toggleList, WatchLayout } from './watch-layout'

const route = getRouteApi('/signed-in/project/$teamId/replay/playlists/$playlistId')
const builtInRoute = getRouteApi('/signed-in/project/$teamId/replay/collections/$kind')

/** As the sidebar names them. */
const KIND = 'session_recording_playlist'

const back = (
  <BackLink to="/project/$teamId/replay/playlists" memoryKey={COLLECTIONS_MEMORY}>
    Collections
  </BackLink>
)

export function PlaylistPage() {
  const teamId = useTeamId()
  const { playlistId } = route.useParams()
  const playlist = useQuery(playlistQuery(teamId, playlistId))
  if (playlist.isPending) return <LoadingState />
  if (playlist.isError) return <ErrorState isPage error={playlist.error} onRetry={() => void playlist.refetch()} />
  // Links to a saved filter of PostHog are the same as those to a collection.
  if (savedFilterOf(playlist.data) !== null && playlist.data.recording_count === 0) {
    return <Navigate to="/project/$teamId/replay" params={{ teamId }} search={{ savedFilterId: playlistId }} replace />
  }
  return <Collection key={playlistId} playlist={playlist.data} />
}

function Collection({ playlist }: { playlist: Playlist }) {
  const teamId = useTeamId()
  const { short_id: id } = playlist
  const navigate = route.useNavigate()
  const { sessionRecordingId } = route.useSearch()
  const recordings = useQuery(playlistRecordingsQuery(teamId, id))
  const { duplicate, pin, remove, refresh } = useCollectionActions()
  const [isAdding, setIsAdding] = useState(false)
  const saved = savedFilterOf(playlist)
  const name = playlist.name || 'Without name'
  const thing = { type: KIND, ref: id, name, href: `/project/${teamId}/replay/playlists/${id}` }
  useRecent(KIND, id, name)
  const save = async (change: { name?: string; description?: string }) => {
    await updatePlaylist(teamId, id, change)
    await refresh()
  }
  const add = (
    <Button size="sm" variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setIsAdding(true)}>
      Add recordings
    </Button>
  )
  return (
    <>
      <SceneHeader
        name={name}
        description={playlist.description}
        onRename={(name) => save({ name })}
        onDescribe={(description) => save({ description })}
        back={back}
        icon={<ListVideo size={18} />}
        actions={
          <>
            {saved && (
              <LinkButton size="sm" icon={<ListFilter size={14} aria-hidden />} to="/project/$teamId/replay" params={{ teamId }} search={{ ...saved.search, savedFilterId: id }}>
                Show what fits the filters
              </LinkButton>
            )}
            <StarButton {...thing} />
            {add}
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Folder">
          <FolderOf {...thing} />
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction icon={<Pin size={14} aria-hidden />} label={playlist.pinned ? 'Unpin' : 'Pin'} onClick={() => pin.mutate(playlist)} />
          <ScenePanelAction icon={<Copy size={14} aria-hidden />} label="Duplicate" onClick={() => duplicate.mutate(playlist)} />
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction danger icon={<Trash2 size={14} aria-hidden />} label="Delete" onClick={() => remove.mutate(playlist)} />
        </ScenePanelSection>
      </ScenePanel>
      {saved && saved.missing.length > 0 && (
        <div className="mb-3">
          <MissingNote missing={saved.missing} />
        </div>
      )}
      <PlayedList
        label="Recordings in this collection"
        collection={{ id, name: playlist.name }}
        rows={recordings.data}
        error={recordings.error}
        onRetry={() => void recordings.refetch()}
        selected={sessionRecordingId}
        onSelect={(next) => void navigate({ search: { sessionRecordingId: next }, replace: true })}
        // Two players at once would both make sounds.
        isCovered={isAdding}
        empty={
          <EmptyState
            icon={<CirclePlay size={20} aria-hidden />}
            title="No recordings in this collection"
            action={
              <Button size="sm" onClick={() => setIsAdding(true)}>
                Add recordings
              </Button>
            }
          />
        }
      />
      <AddDialog playlist={playlist} rows={recordings.data} open={isAdding} onClose={() => setIsAdding(false)} />
    </>
  )
}

export function BuiltInPage() {
  const teamId = useTeamId()
  const params = builtInRoute.useParams()
  const navigate = builtInRoute.useNavigate()
  const { sessionRecordingId } = builtInRoute.useSearch()
  const kind = BUILT_IN.find((name) => name === params.kind) ?? 'history'
  const recordings = useQuery(builtInRecordingsQuery(teamId, kind))
  const { name, description } = BUILT_IN_NAMES[kind]
  return (
    <>
      <SceneHeader name={name} description={description} back={back} icon={<ListVideo size={18} />} />
      <PlayedList
        key={kind}
        label={name}
        rows={recordings.data}
        error={recordings.error}
        onRetry={() => void recordings.refetch()}
        selected={sessionRecordingId}
        onSelect={(next) => void navigate({ search: { sessionRecordingId: next }, replace: true })}
        empty={<EmptyState icon={<CirclePlay size={20} aria-hidden />} title="No recordings here yet" />}
      />
    </>
  )
}

interface PlayedListProps {
  label: string
  rows: Recording[] | undefined
  error: Error | null
  onRetry: () => void
  collection?: { id: string; name: string }
  selected: string | undefined
  onSelect: (id: string | undefined) => void
  isCovered?: boolean
  empty: ReactNode
}

/** A list that does not change by filters, and the player next to it. */
function PlayedList({ label, rows, error, onRetry, collection, selected, onSelect, isCovered = false, empty }: PlayedListProps) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const { autoplay, isListOpen } = usePreferences()
  const [first, setFirst] = useState<string>()
  // It stays when it counts as watched a moment later.
  const isFirstGone = first === undefined || !rows?.some(({ id }) => id === first)
  const start = rows && firstUnwatched(rows)
  useEffect(() => {
    if (isFirstGone) setFirst(start)
  }, [isFirstGone, start])
  const current = selected ?? first
  const next = nextOf(rows ?? [], current, autoplay ?? 'older')
  return (
    <WatchLayout
      list={
        <RecordingsBox
          label={label}
          rows={rows}
          error={error}
          onRetry={onRetry}
          current={current}
          onOpen={onSelect}
          nextId={autoplay === null ? undefined : next?.id}
          collection={collection}
          empty={empty}
          onCollapse={() => toggleList(true)}
        />
      }
    >
      {current === undefined || isCovered ? (
        <EmptyState icon={<CirclePlay size={20} aria-hidden />} title={rows === undefined ? 'Loading recordings…' : 'No recording selected'} />
      ) : (
        <RecordingView
          key={current}
          recordingId={current}
          onNext={next && (() => onSelect(next.id))}
          nextLabel={next && nameOf(next)}
          onToggleList={() => toggleList(isListOpen)}
          onFilter={(some) => void navigate({ to: '/project/$teamId/replay', params: { teamId }, search: some })}
          onDeleted={() => onSelect(next?.id)}
        />
      )}
    </WatchLayout>
  )
}

interface AddDialogProps {
  playlist: Playlist
  rows: Recording[] | undefined
  open: boolean
  onClose: () => void
}

/** Searches all recordings, and adds those that are ticked. */
function AddDialog({ playlist, rows, open, onClose }: AddDialogProps) {
  return (
    <Base.Root open={open} onOpenChange={(next) => !next && onClose()}>
      <Base.Portal>
        <Base.Backdrop className="fixed inset-0 z-40 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <Base.Popup
          data-dialog
          className="fixed top-1/2 left-1/2 z-40 flex max-h-[calc(100dvh-2rem)] w-[90vw] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-lg border border-line bg-raised shadow-popup outline-none"
        >
          <div className="flex items-start gap-4 px-4 pt-3 pb-2">
            <div className="min-w-0 flex-1">
              <Base.Title className="text-lg font-semibold">Add recordings to {playlist.name || 'this collection'}</Base.Title>
              <Base.Description className="text-muted">Filter the list, tick the recordings you want, then add them.</Base.Description>
            </div>
            <Base.Close render={<IconButton label="Close" icon={<X size={16} aria-hidden />} />} />
          </div>
          {open && <Adder playlist={playlist} rows={rows} onClose={onClose} />}
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}

function Adder({ playlist, rows, onClose }: Omit<AddDialogProps, 'open'>) {
  const teamId = useTeamId()
  const { refresh } = useCollectionActions()
  const [filters, setFilters] = useState<Filters>({})
  const [savedId, setSavedId] = useState<string>()
  const [selected, setSelected] = useState<string>()
  const [ids, setIds] = useState<ReadonlySet<string>>(new Set())
  const add = useMutation({
    mutationFn: () => addManyToPlaylist(teamId, playlist.short_id, [...ids]),
    onSuccess: async ({ changed_count }) => {
      await refresh()
      setIds(new Set())
      toast.success(changed_count === 0 ? 'They are in it already' : `${plural(changed_count, 'recording')} added`)
    },
    onError: (error) => toast.error('Could not add the recordings', error.message),
  })
  const already = rows?.filter(({ id }) => ids.has(id)).length ?? 0
  return (
    <>
      <div className="min-h-0 flex-1 overflow-y-auto px-4 pt-1">
        <Watch
          embedded
          filters={filters}
          savedId={savedId}
          onFilters={(next, id) => {
            setFilters(next)
            setSavedId(id)
          }}
          selected={selected}
          onSelect={setSelected}
          picks={{ ids, onChange: setIds }}
        />
      </div>
      <div className="flex flex-wrap items-center justify-end gap-2 px-4 py-3">
        {already > 0 && <span className="text-muted">{already} of them already in it</span>}
        <Button onClick={onClose}>Done</Button>
        <Button
          variant="primary"
          loading={add.isPending}
          disabledReason={ids.size === 0 ? 'Select recordings in the list first' : undefined}
          onClick={() => add.mutate()}
        >
          Add {plural(ids.size, 'recording')}
        </Button>
      </div>
    </>
  )
}
