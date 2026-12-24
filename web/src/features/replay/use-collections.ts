import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { toast } from '@/components/toast'

import { createPlaylist, deletePlaylist, type Playlist, updatePlaylist } from './api'

const nameOf = ({ name }: Playlist) => name || 'Collection'

/** Somebody who only wants to begin gives it a name later, on its page. */
export const NO_NAME = 'Untitled collection'

/** What can be done with a collection, on its page and in the list. */
export function useCollectionActions() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['playlists', teamId] })
  const open = ({ short_id }: Playlist) =>
    navigate({ to: '/project/$teamId/replay/playlists/$playlistId', params: { teamId, playlistId: short_id } })
  const create = useMutation({
    mutationFn: (name: string) => createPlaylist(teamId, { name }),
    onSuccess: async (playlist) => {
      await open(playlist)
      await refresh()
    },
    onError: (error) => toast.error('Could not create the collection', error.message),
  })
  const duplicate = useMutation({
    mutationFn: (playlist: Playlist) => createPlaylist(teamId, { name: `${nameOf(playlist)} (copy)`, copy_of: playlist.short_id }),
    onSuccess: async (copy) => {
      await open(copy)
      await refresh()
      toast.success('Collection duplicated')
    },
    onError: (error) => toast.error('Could not duplicate the collection', error.message),
  })
  const pin = useMutation({
    mutationFn: ({ short_id, pinned }: Playlist) => updatePlaylist(teamId, short_id, { pinned: pinned !== true }),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not change the collection', error.message),
  })
  const remove = useMutation({
    mutationFn: ({ short_id }: Playlist) => deletePlaylist(teamId, short_id),
    onSuccess: async (_, playlist) => {
      await navigate({ to: '/project/$teamId/replay/playlists', params: { teamId } })
      await refresh()
      toast.undo(`${nameOf(playlist)} deleted`, async () => {
        await updatePlaylist(teamId, playlist.short_id, { deleted: false })
        await refresh()
      })
    },
    onError: (error) => toast.error('Could not delete the collection', error.message),
  })
  return { create, duplicate, pin, remove, refresh }
}
