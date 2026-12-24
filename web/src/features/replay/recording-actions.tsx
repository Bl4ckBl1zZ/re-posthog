import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ArrowUpRight, ListPlus, Plus } from 'lucide-react'
import { type ReactElement, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Popover } from '@/components/popover'
import { ErrorState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import {
  addManyToPlaylist,
  addToPlaylist,
  createPlaylist,
  deleteRecordings,
  type Playlist,
  playlistsQuery,
  playlistsWithQuery,
  removeFromPlaylist,
} from './api'
import { savedFilterOf } from './saved'

/** Collections of PostHog and of us hold recordings. Saved filters hold none. */
export const isCollection = (playlist: Playlist) => savedFilterOf(playlist) === null

/** The number of collections that have a recording. Asked for once, for the badge and the popover. */
const useCollections = (sessionId: string | undefined) => {
  const teamId = useTeamId()
  const all = useQuery({ ...playlistsQuery(teamId), enabled: sessionId === undefined })
  const withOne = useQuery({ ...playlistsWithQuery(teamId, sessionId ?? ''), enabled: sessionId !== undefined })
  return sessionId === undefined ? all : withOne
}

interface CollectionsProps {
  /** One recording, with marks where it is already, or several that are all added. */
  ids: string[]
  trigger: ReactElement
  onDone?: () => void
}

/** Puts recordings into collections, and takes one out again. */
export function CollectionsPopover({ ids, trigger, onDone }: CollectionsProps) {
  const [open, setOpen] = useState(false)
  return (
    <Popover label="Collections" align="end" trigger={trigger} open={open} onOpenChange={setOpen}>
      {open && (
        <Collections
          ids={ids}
          onDone={() => {
            setOpen(false)
            onDone?.()
          }}
        />
      )}
    </Popover>
  )
}

function Collections({ ids, onDone }: { ids: string[]; onDone: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const only = ids.length === 1 ? ids[0] : undefined
  const playlists = useCollections(only)
  const [search, setSearch] = useState('')
  const [isNew, setIsNew] = useState(false)
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
  const toggle = useMutation({
    mutationFn: ({ short_id, contains }: Playlist) =>
      contains ? removeFromPlaylist(teamId, short_id, only ?? '') : addToPlaylist(teamId, short_id, only ?? ''),
    onSuccess: async (_, { name, contains }) => {
      await refresh()
      toast.success(contains ? `Removed from ${name || 'the collection'}` : `Added to ${name || 'the collection'}`)
    },
    onError: (error) => toast.error('Could not change the collection', error.message),
  })
  const addAll = useMutation({
    mutationFn: ({ short_id }: Playlist) => addManyToPlaylist(teamId, short_id, ids),
    onSuccess: async ({ changed_count }, { name }) => {
      await refresh()
      toast.success(`${plural(changed_count, 'recording')} added to ${name || 'the collection'}`)
      onDone()
    },
    onError: (error) => toast.error('Could not add the recordings', error.message),
  })
  const create = useMutation({
    mutationFn: ({ name }: { name: string }) => createPlaylist(teamId, { name }),
    onSuccess: async (playlist) => {
      setIsNew(false)
      if (only === undefined) return addAll.mutate(playlist)
      await addToPlaylist(teamId, playlist.short_id, only)
      await refresh()
      toast.success(`Added to ${playlist.name}`)
    },
  })
  const text = search.trim().toLowerCase()
  const shown = playlists.data?.filter((playlist) => isCollection(playlist) && playlist.name.toLowerCase().includes(text))
  if (isNew) {
    return (
      <div className="w-80 p-3">
        <Form<{ name: string }> onSubmit={create.mutate} error={create.error}>
          <TextField label="Name of the new collection" name="name" required maxLength={400} autoFocus />
          <div className="flex justify-end gap-2">
            <Button size="sm" onClick={() => setIsNew(false)}>
              Cancel
            </Button>
            <Button size="sm" type="submit" variant="primary" loading={create.isPending || addAll.isPending}>
              Create and add
            </Button>
          </div>
        </Form>
      </div>
    )
  }
  return (
    <div className="flex w-80 flex-col gap-2 p-2">
      <Input type="search" autoFocus aria-label="Search collections" placeholder="Search collections…" value={search} onValueChange={setSearch} />
      {playlists.isPending ? (
        <LoadingState label="Loading collections…" />
      ) : playlists.isError ? (
        <ErrorState error={playlists.error} onRetry={() => void playlists.refetch()} />
      ) : shown?.length === 0 ? (
        <p className="px-1 py-3 text-center text-muted">{text === '' ? 'No collections yet' : 'No collection has this name'}</p>
      ) : (
        <ul aria-label="Collections" className="max-h-72 overflow-y-auto">
          {shown?.map((playlist) => (
            <li key={playlist.short_id} className="flex items-center gap-1 rounded-sm px-1 hover:bg-sunken">
              <div className="min-w-0 flex-1 py-1.5">
                {only === undefined ? (
                  <button type="button" disabled={addAll.isPending} onClick={() => addAll.mutate(playlist)} className="w-full truncate text-left">
                    {playlist.name || 'Without name'}
                  </button>
                ) : (
                  <Checkbox
                    label={playlist.name || 'Without name'}
                    checked={playlist.contains === true}
                    disabled={toggle.isPending}
                    onChange={() => toggle.mutate(playlist)}
                  />
                )}
              </div>
              <Link
                to="/project/$teamId/replay/playlists/$playlistId"
                params={{ teamId, playlistId: playlist.short_id }}
                aria-label={`Open ${playlist.name || 'the collection'}`}
                title="Open the collection"
                className="rounded-sm p-1 text-muted hover:text-text"
              >
                <ArrowUpRight size={14} aria-hidden />
              </Link>
            </li>
          ))}
        </ul>
      )}
      <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => setIsNew(true)}>
        New collection
      </Button>
    </div>
  )
}

/** For one recording, with the number of collections that have it. */
export function AddToCollection({ sessionId }: { sessionId: string }) {
  const playlists = useCollections(sessionId)
  const count = playlists.data?.filter(({ contains }) => contains).length ?? 0
  return (
    <CollectionsPopover
      ids={[sessionId]}
      trigger={
        <Button size="sm" icon={<ListPlus size={14} aria-hidden />}>
          Add to collection {count > 0 && <Badge>{count}</Badge>}
        </Button>
      }
    />
  )
}

interface DeleteDialogProps {
  ids: string[]
  open: boolean
  onOpenChange: (open: boolean) => void
  onDeleted: () => void
}

export function DeleteDialog({ ids, open, onOpenChange, onDeleted }: DeleteDialogProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const remove = useMutation({
    mutationFn: () => deleteRecordings(teamId, ids),
    onSuccess: ({ deleted_count }) => {
      onOpenChange(false)
      onDeleted()
      for (const key of ['recordings', 'playlists', 'recording-exists']) void queryClient.invalidateQueries({ queryKey: [key, teamId] })
      toast.success(`${plural(deleted_count, 'recording')} deleted`)
    },
  })
  const what = ids.length === 1 ? 'recording' : `${ids.length} recordings`
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={onOpenChange}
      title={ids.length === 1 ? 'Delete this recording?' : `Delete ${what}?`}
      confirmLabel={`Delete ${what}`}
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      {ids.length === 1 ? 'It is' : 'They are'} gone for good, also from collections. The events of the session stay.
    </ConfirmDialog>
  )
}
