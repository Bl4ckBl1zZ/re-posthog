import { useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { toast } from '@/components/toast'

import { type Action, actionQuery, updateAction } from './api'

/** Pins an action to the top of the list, or takes it off. */
export function usePin() {
  const teamId = useTeamId()
  const client = useQueryClient()
  return useMutation({
    mutationFn: ({ id, pinned_at }: Pick<Action, 'id' | 'pinned_at'>) =>
      updateAction(teamId, id, { pinned_at: pinned_at === null ? new Date().toISOString() : null }),
    onSuccess: async (next) => {
      client.setQueryData(actionQuery(teamId, next.id).queryKey, next)
      await client.invalidateQueries({ queryKey: ['actions', teamId, 'list'] })
    },
    onError: (error) => toast.error(error.message),
  })
}
