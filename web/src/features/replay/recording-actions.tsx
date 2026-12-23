import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ListPlus, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { addToPlaylist, createPlaylist, deleteRecordings, type Playlist, type PlaylistInput, playlistsQuery } from './api'

interface NewPlaylistProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  filters?: PlaylistInput['filters']
  onCreated: (playlist: Playlist) => void
}

export function NewPlaylist({ open, onOpenChange, title, filters = {}, onCreated }: NewPlaylistProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const create = useMutation({
    mutationFn: ({ name }: { name: string }) => createPlaylist(teamId, { name, filters }),
    onSuccess: async (playlist) => {
      await queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
      onOpenChange(false)
      onCreated(playlist)
    },
  })
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={title} size="sm">
      <Form<{ name: string }> onSubmit={create.mutate} error={create.error}>
        <TextField label="Name" name="name" required maxLength={400} />
        <DialogActions>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

export function AddToPlaylist({ sessionId }: { sessionId: string }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const playlists = useQuery(playlistsQuery(teamId))
  const [isNew, setIsNew] = useState(false)
  const add = useMutation({
    mutationFn: ({ short_id }: Playlist) => addToPlaylist(teamId, short_id, sessionId),
    onSuccess: (_, { name }) => {
      void queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
      toast.success(`Added to ${name}`)
    },
    onError: (error) => toast.error('Could not add the recording', error.message),
  })
  return (
    <>
      <Menu
        align="end"
        trigger={
          <Button icon={<ListPlus size={14} aria-hidden />} loading={add.isPending}>
            Add to playlist
          </Button>
        }
      >
        {playlists.data?.map((playlist) => (
          <MenuItem key={playlist.short_id} onSelect={() => add.mutate(playlist)}>
            <span className="truncate">{playlist.name || 'Without name'}</span>
          </MenuItem>
        ))}
        {(playlists.data?.length ?? 0) > 0 && <MenuSeparator />}
        <MenuItem icon={<Plus size={14} aria-hidden />} onSelect={() => setIsNew(true)}>
          New playlist
        </MenuItem>
      </Menu>
      <NewPlaylist open={isNew} onOpenChange={setIsNew} title="New playlist" onCreated={add.mutate} />
    </>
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
      void queryClient.invalidateQueries({ queryKey: ['recordings', teamId] })
      void queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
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
      {ids.length === 1 ? 'It is' : 'They are'} gone for good, also from playlists. The events of the session stay.
    </ConfirmDialog>
  )
}

export function DeleteRecording({ sessionId, onDeleted }: { sessionId: string; onDeleted: () => void }) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setOpen(true)}>
        Delete
      </Button>
      <DeleteDialog ids={[sessionId]} open={open} onOpenChange={setOpen} onDeleted={onDeleted} />
    </>
  )
}
