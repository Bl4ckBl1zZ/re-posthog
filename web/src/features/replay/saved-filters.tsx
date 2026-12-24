import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link2, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe, useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { EmptyState, ErrorState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'

import { createPlaylist, deletePlaylist, type Playlist, playlistsQuery, updatePlaylist } from './api'
import { countFilters, type Filters, plain, sameFilters } from './filters'
import { savedFilterOf } from './saved'

export interface Saved {
  playlist: Playlist
  search: Filters
  /** What our list cannot do of it. */
  missing: string[]
}

/** Saved filters are playlists that hold filters. */
export function useSavedFilters(): { data: Saved[] | undefined; error: Error | null; refetch: () => void } {
  const teamId = useTeamId()
  const playlists = useQuery(playlistsQuery(teamId))
  const data = playlists.data?.flatMap((playlist): Saved[] => {
    const saved = savedFilterOf(playlist)
    return saved ? [{ playlist, ...saved }] : []
  })
  return { data, error: playlists.error, refetch: () => void playlists.refetch() }
}

/** Without what everybody has, such as the usual order. */
const kept = ({ order, direction, withoutTests, ...filters }: Filters): Filters =>
  plain({
    ...filters,
    // A saved filter without it shows them.
    ...(withoutTests && { withoutTests }),
    ...(order !== undefined && order !== 'start_time' && { order }),
    ...(direction !== undefined && direction !== 'desc' && { direction }),
  })

export const isEdited = (saved: Saved, filters: Filters) => !sameFilters(kept(saved.search), kept(filters))

export function useSaveFilter() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
  const create = useMutation({
    mutationFn: ({ name, filters }: { name: string; filters: Filters }) => createPlaylist(teamId, { name, filters: { search: kept(filters) } }),
    onSuccess: refresh,
  })
  const update = useMutation({
    mutationFn: ({ id, name, filters }: { id: string; name?: string; filters?: Filters }) =>
      updatePlaylist(teamId, id, { ...(name !== undefined && { name }), ...(filters && { filters: { search: kept(filters) } }) }),
    onSuccess: async () => {
      await refresh()
      toast.success('Filter saved')
    },
    onError: (error) => toast.error('Could not save the filter', error.message),
  })
  const remove = useMutation({
    mutationFn: ({ short_id }: Playlist) => deletePlaylist(teamId, short_id),
    onSuccess: async (_, { short_id, name }) => {
      await refresh()
      toast.undo(`${name || 'Filter'} deleted`, async () => {
        await updatePlaylist(teamId, short_id, { deleted: false })
        await refresh()
      })
    },
    onError: (error) => toast.error('Could not delete the filter', error.message),
  })
  return { create, update, remove }
}

interface SaveDialogProps {
  open: boolean
  onClose: () => void
  filters: Filters
  onSaved: (playlist: Playlist) => void
}

export function SaveDialog({ open, onClose, filters, onSaved }: SaveDialogProps) {
  const { create } = useSaveFilter()
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Save filters" size="sm">
      <Form<{ name: string }>
        onSubmit={({ name }) =>
          create.mutate(
            { name, filters },
            {
              onSuccess: (playlist) => {
                toast.success(`${name} is saved`)
                onSaved(playlist)
                onClose()
              },
            },
          )
        }
        error={create.error}
      >
        <TextField label="Name" name="name" required maxLength={400} autoFocus />
        <DialogActions>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

/** What of a filter from PostHog does not work here. */
export function MissingNote({ missing }: { missing: readonly string[] }) {
  if (missing.length === 0) return null
  return (
    <Banner tone="warning">
      This filter comes from PostHog. This part of it does not work here and is left out, so the list can show more recordings than in PostHog:
      <ul className="mt-1 list-disc pl-5">
        {missing.map((name) => (
          <li key={name} className="wrap-anywhere">
            {name}
          </li>
        ))}
      </ul>
    </Banner>
  )
}

interface SavedTableProps {
  current: string | undefined
  onOpen: (saved: Saved) => void
}

/** All saved filters, to open, share and delete. */
export function SavedTable({ current, onOpen }: SavedTableProps) {
  const teamId = useTeamId()
  const me = useMe()
  const { data, error, refetch } = useSavedFilters()
  const { remove } = useSaveFilter()
  const [search, setSearch] = useState('')
  const [creator, setCreator] = useState('anybody')
  const text = search.trim().toLowerCase()
  const creators = new Map(data?.flatMap(({ playlist: { created_by: id, created_by_name: name } }) => (id === null ? [] : [[String(id), name ?? `User ${id}`] as const])))
  const rows = data?.filter(
    ({ playlist }) => playlist.name.toLowerCase().includes(text) && (creator === 'anybody' || String(playlist.created_by) === creator),
  )
  const copy = (id: string) =>
    void copyText(`${window.location.origin}/project/${teamId}/replay?savedFilterId=${encodeURIComponent(id)}`).then(
      () => toast.success('Link copied'),
      (reason: Error) => toast.error('Could not copy the link', reason.message),
    )
  if (error && !data) return <ErrorState error={error} onRetry={refetch} />
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap gap-2">
        <div className="w-64 max-w-full">
          <Input type="search" aria-label="Search saved filters" placeholder="Search saved filters…" value={search} onValueChange={setSearch} />
        </div>
        <Select
          inline
          aria-label="Created by"
          value={creator}
          options={[{ value: 'anybody', label: 'Any creator' }, ...[...creators].map(([value, name]) => ({ value, label: name === me.name || name === me.email ? `${name} (you)` : name }))]}
          onChange={setCreator}
        />
      </div>
      <DataTable
        label="Saved filters"
        rows={rows}
        rowKey={({ playlist }) => playlist.short_id}
        selectedKey={current ?? null}
        defaultSort={{ column: 'created', descending: true }}
        columns={[
          { id: 'count', header: 'Filters', align: 'right', sortValue: (row) => countFilters(row.search), cell: (row) => countFilters(row.search) },
          {
            id: 'name',
            header: 'Name',
            sortValue: ({ playlist }) => playlist.name.toLowerCase(),
            cell: (row) => (
              <button type="button" className="rounded-sm text-left font-medium wrap-anywhere hover:text-accent" onClick={() => onOpen(row)}>
                {row.playlist.name || 'Without name'}
              </button>
            ),
          },
          { id: 'by', header: 'Created by', belowOnPhone: true, sortValue: ({ playlist }) => playlist.created_by_name, cell: ({ playlist }) => <Author of={playlist.created_by_name} /> },
          { id: 'created', header: 'Created', belowOnPhone: true, sortValue: ({ playlist }) => playlist.created_at, cell: ({ playlist }) => <TimeAgo value={playlist.created_at} /> },
          {
            id: 'actions',
            header: 'Actions',
            hideHeader: true,
            align: 'right',
            cell: ({ playlist }) => (
              <span className="flex justify-end">
                <IconButton size="sm" label={`Copy the link to ${playlist.name}`} icon={<Link2 size={14} aria-hidden />} onClick={() => copy(playlist.short_id)} />
                <IconButton size="sm" label={`Delete ${playlist.name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => remove.mutate(playlist)} />
              </span>
            ),
          },
        ]}
        empty={
          <EmptyState title={data?.length === 0 ? 'No saved filters yet' : 'Nothing found'}>
            {data?.length === 0 && 'Set some filters, and choose “Save as new filter”.'}
          </EmptyState>
        }
      />
    </div>
  )
}
