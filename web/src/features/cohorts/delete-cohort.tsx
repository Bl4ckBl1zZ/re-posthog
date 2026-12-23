import { useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { ConfirmDialog } from '@/components/dialog'
import { toast } from '@/components/toast'

import { type Cohort, updateCohort } from './api'

interface DeleteCohortProps {
  /** The dialog is open while there is one. */
  cohort: Cohort | null
  onClose: () => void
  onDeleted?: () => void
}

export function DeleteCohort({ cohort, onClose, onDeleted }: DeleteCohortProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const remove = useMutation({
    mutationFn: (id: number) => updateCohort(teamId, id, { deleted: true }),
    onSuccess: async () => {
      onClose()
      toast.success('Cohort deleted')
      onDeleted?.()
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId, 'list'] })
    },
  })
  return (
    <ConfirmDialog
      open={cohort !== null}
      onOpenChange={(open) => {
        if (open) return
        remove.reset()
        onClose()
      }}
      title="Delete cohort"
      confirmLabel="Delete cohort"
      pending={remove.isPending}
      error={remove.error}
      onConfirm={() => cohort && remove.mutate(cohort.id)}
    >
      {cohort?.name} is gone from all lists. The persons in it stay.
    </ConfirmDialog>
  )
}
