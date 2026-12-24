import { useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { toast } from '@/components/toast'

import { type RecordingSettings, recordingSettingsQuery, updateRecordingSettings } from './api'
import { toBody, type Values } from './settings'

const merged = (before: RecordingSettings, change: Partial<RecordingSettings>): RecordingSettings => ({
  ...before,
  ...change,
  settings: { ...before.settings, ...change.settings },
})

export type Save = (changed: Partial<Values>) => void

/** Saves every change at once. The page shows it before the server has answered. */
export function useSave(): Save {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const { queryKey } = recordingSettingsQuery(teamId)
  const mutationKey = ['recording-settings', teamId]
  const { mutate } = useMutation({
    mutationKey,
    // In the order in which they were made, as each one replaces whole objects.
    scope: { id: mutationKey.join(' ') },
    mutationFn: (body: Partial<RecordingSettings>) => updateRecordingSettings(teamId, body),
    onSuccess: (next) => {
      // An answer to an earlier change does not know the later ones yet.
      if (queryClient.isMutating({ mutationKey }) <= 1) queryClient.setQueryData(queryKey, next)
      void queryClient.invalidateQueries({ queryKey: ['environment', teamId], predicate: (query) => query.queryKey.length < 3 })
      toast.success('Recording settings saved')
    },
    onError: (error) => {
      void queryClient.invalidateQueries({ queryKey })
      toast.error('Could not save the setting', error.message)
    },
  })
  return (changed) => {
    const before = queryClient.getQueryData(queryKey)
    if (!before) return
    const body = toBody(changed, before)
    queryClient.setQueryData(queryKey, merged(before, body))
    mutate(body)
  }
}
