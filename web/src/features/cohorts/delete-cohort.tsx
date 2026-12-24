import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { LoadingState } from '@/components/states'
import { toast } from '@/components/toast'

import { type Cohort, updateCohort, usageQuery } from './api'
import { sectionsOf, UsedInList } from './used-in'

interface DeleteCohortProps {
  /** The dialog is open while there is one. */
  cohort: Cohort | null
  onClose: () => void
  onDeleted?: () => void
}

/** Asks before a cohort goes away. If something uses it, it says what, and where to change that. */
export function DeleteCohort({ cohort, onClose, onDeleted }: DeleteCohortProps) {
  return (
    <Dialog open={cohort !== null} onOpenChange={(open) => !open && onClose()} title="Delete cohort?" size="sm">
      {cohort && <Question cohort={cohort} onClose={onClose} {...(onDeleted && { onDeleted })} />}
    </Dialog>
  )
}

function Question({ cohort, onClose, onDeleted }: DeleteCohortProps & { cohort: Cohort }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  // Always as it is now: somebody may have changed it in another tab.
  const usage = useQuery({ ...usageQuery(teamId, cohort.id), staleTime: 0, gcTime: 0 })
  const refresh = () => client.invalidateQueries({ queryKey: ['cohorts', teamId] })
  const remove = useMutation({
    mutationFn: () => updateCohort(teamId, cohort.id, { deleted: true }),
    onSuccess: async () => {
      onClose()
      toast.undo(`${cohort.name || 'Cohort'} has been deleted`, async () => {
        await updateCohort(teamId, cohort.id, { deleted: false })
        await refresh()
      })
      onDeleted?.()
      await refresh()
    },
  })
  const blockers = usage.data ? sectionsOf(usage.data) : []
  // If this cannot be asked, the server still says no.
  const isAsking = usage.isPending
  return (
    <div className="flex flex-col gap-4">
      {isAsking ? (
        <LoadingState label="Looking for what uses it…" />
      ) : blockers.length > 0 ? (
        <>
          <p>
            <strong>{cohort.name}</strong> cannot be deleted while something uses it. Take it out there first:
          </p>
          <UsedInList sections={blockers} />
        </>
      ) : (
        <p>
          <strong>{cohort.name}</strong> is gone from all lists. The persons in it stay.
        </p>
      )}
      {remove.error && <Banner tone="danger">{remove.error.message}</Banner>}
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="danger" disabled={isAsking || blockers.length > 0} loading={remove.isPending} onClick={() => remove.mutate()}>
          Delete cohort
        </Button>
      </DialogActions>
    </div>
  )
}
