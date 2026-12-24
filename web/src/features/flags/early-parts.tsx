import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'

import { type EarlyAccessFeature, type EarlyAccessInput, earlyKey, flagsKey, type Stage, updateEarly } from './api'
import { AskDialog } from './ask-dialog'

export const STAGE_LABELS: Record<Stage, string> = {
  draft: 'Draft',
  concept: 'Concept',
  alpha: 'Alpha',
  beta: 'Beta',
  'general-availability': 'General availability',
  archived: 'Archived',
}
/** Where a feature can go. `Draft` is only its start. */
export const NEXT_STAGES: { value: Stage; about: string }[] = [
  { value: 'concept', about: 'Users can opt in to register interest, but the feature flag will not be enabled for them.' },
  { value: 'alpha', about: 'Early testing. Opted-in users will have the feature flag enabled.' },
  { value: 'beta', about: 'Wider testing. Opted-in users will have the feature flag enabled.' },
  { value: 'general-availability', about: 'Feature becomes read-only. All opted-in users retain access.' },
]

export function StageTag({ stage }: { stage: Stage }) {
  const tone = stage === 'beta' ? 'warning' : stage === 'general-availability' ? 'success' : undefined
  return <Badge {...(tone && { tone })}>{STAGE_LABELS[stage]}</Badge>
}

/** Features and flags show each other. */
export function useEarlyRefresh() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  return () =>
    Promise.all([
      queryClient.invalidateQueries({ queryKey: earlyKey(teamId) }),
      queryClient.invalidateQueries({ queryKey: flagsKey(teamId) }),
    ])
}

export function useEarlyChange(message = 'Feature saved') {
  const teamId = useTeamId()
  const refresh = useEarlyRefresh()
  return useMutation({
    mutationFn: ({ id, change }: { id: string; change: EarlyAccessInput }) => updateEarly(teamId, id, change),
    onSuccess: async () => {
      await refresh()
      toast.success(message)
    },
    onError: (error) => toast.error(error.message),
  })
}

interface ReleaseProps {
  feature: EarlyAccessFeature
  pending: boolean
  error: Error | null
  onClose: () => void
  onRelease: (toAll: boolean) => void
}

/** The last step has no way back, so it is asked about. */
export function ReleaseDialog({ feature, pending, error, onClose, onRelease }: ReleaseProps) {
  const [toAll, setToAll] = useState(false)
  return (
    <AskDialog
      open
      onClose={onClose}
      title="Promote to general availability?"
      error={error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={pending} onClick={() => onRelease(toAll)}>
            Promote to GA
          </Button>
        </>
      }
    >
      <p>“{feature.name}” becomes read-only, and this cannot be undone. Everybody who opted in keeps the feature.</p>
      <Checkbox
        label="Roll out to all users — include users who previously opted out"
        hint="Replaces the release conditions of the flag."
        checked={toAll}
        onChange={setToAll}
      />
    </AskDialog>
  )
}
