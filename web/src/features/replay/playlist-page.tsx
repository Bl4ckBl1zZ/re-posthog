import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ListFilter, Pencil, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton, LinkButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'

import { deletePlaylist, type Playlist, playlistQuery, playlistRecordingsQuery, removeFromPlaylist, updatePlaylist } from './api'
import { readFilters } from './filters'
import { RecordingTable } from './recording-table'

const route = getRouteApi('/signed-in/project/$teamId/replay/playlists/$playlistId')

export function PlaylistPage() {
  const teamId = useTeamId()
  const { playlistId } = route.useParams()
  const playlist = useQuery(playlistQuery(teamId, playlistId))
  if (playlist.isPending) return <LoadingState />
  if (playlist.isError) return <ErrorState isPage error={playlist.error} onRetry={() => void playlist.refetch()} />
  return <Loaded key={playlistId} playlist={playlist.data} />
}

function Loaded({ playlist }: { playlist: Playlist }) {
  const teamId = useTeamId()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const { short_id: id } = playlist
  const recordings = useQuery(playlistRecordingsQuery(teamId, id))
  const [isEditing, setIsEditing] = useState(false)
  const [isDeleting, setIsDeleting] = useState(false)
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })

  const edit = useMutation({
    mutationFn: (values: { name: string; description: string }) => updatePlaylist(teamId, id, values),
    onSuccess: async () => {
      await refresh()
      setIsEditing(false)
      toast.success('Playlist saved')
    },
  })
  const destroy = useMutation({
    mutationFn: () => deletePlaylist(teamId, id),
    onSuccess: async () => {
      toast.success('Playlist deleted')
      await navigate({ to: '/project/$teamId/replay/playlists', params: { teamId } })
      queryClient.removeQueries({ queryKey: ['playlists', teamId, id] })
      await refresh()
    },
  })
  const remove = useMutation({
    mutationFn: (sessionId: string) => removeFromPlaylist(teamId, id, sessionId),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not remove the recording', error.message),
  })
  const { search } = playlist.filters
  return (
    <>
      <PageHeader
        title={playlist.name || 'Without name'}
        description={playlist.description}
        back={
          <Link to="/project/$teamId/replay/playlists" params={{ teamId }} className="hover:text-text hover:underline">
            Playlists
          </Link>
        }
        actions={
          <>
            {search && (
              <LinkButton
                icon={<ListFilter size={14} aria-hidden />}
                to="/project/$teamId/replay"
                params={{ teamId }}
                search={readFilters({ ...search })}
              >
                Show what fits the filters
              </LinkButton>
            )}
            <Button icon={<Pencil size={14} aria-hidden />} onClick={() => setIsEditing(true)}>
              Edit
            </Button>
            <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setIsDeleting(true)}>
              Delete
            </Button>
          </>
        }
      />
      <RecordingTable
        label="Recordings in this playlist"
        rows={recordings.data}
        error={recordings.error}
        onRetry={() => void recordings.refetch()}
        action={{
          header: 'Remove',
          cell: (row) => (
            <IconButton
              size="sm"
              label={`Remove the recording of ${row.distinct_id}`}
              icon={<X size={14} aria-hidden />}
              onClick={() => remove.mutate(row.id)}
            />
          ),
        }}
        empty={
          <EmptyState title="No recordings in this playlist">
            Open a recording and choose “Add to playlist”.
          </EmptyState>
        }
      />
      <Dialog open={isEditing} onOpenChange={setIsEditing} title="Edit playlist">
        <Form<{ name: string; description: string }> onSubmit={edit.mutate} error={edit.error}>
          <TextField label="Name" name="name" required maxLength={400} defaultValue={playlist.name} />
          <Field label="Description" name="description">
            <TextArea defaultValue={playlist.description} />
          </Field>
          <DialogActions>
            <Button type="submit" variant="primary" loading={edit.isPending}>
              Save
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      <ConfirmDialog
        open={isDeleting}
        onOpenChange={setIsDeleting}
        title="Delete this playlist?"
        confirmLabel="Delete playlist"
        onConfirm={() => destroy.mutate()}
        pending={destroy.isPending}
        error={destroy.error}
      >
        The recordings in it stay, until they expire like all others.
      </ConfirmDialog>
    </>
  )
}
