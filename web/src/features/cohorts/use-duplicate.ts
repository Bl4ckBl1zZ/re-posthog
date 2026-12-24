import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { toast } from '@/components/toast'

import { type Cohort, copyAsStatic, createCohort } from './api'

/** Copies a cohort and opens the copy: with its criteria, or with who is in it now. */
export function useDuplicate() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  return useMutation({
    mutationFn: ({ cohort, as }: { cohort: Cohort; as: 'static' | 'dynamic' }) =>
      as === 'static'
        ? copyAsStatic(teamId, cohort.id)
        : createCohort(teamId, { name: `${cohort.name} (dynamic copy)`, description: cohort.description, filters: cohort.filters }),
    onSuccess: async (made) => {
      toast.success('Cohort duplicated')
      await client.invalidateQueries({ queryKey: ['cohorts', teamId] })
      await navigate({ to: '/project/$teamId/cohorts/$cohortId', params: { teamId, cohortId: String(made.id) } })
    },
    onError: (error) => toast.error('The cohort was not duplicated', error.message),
  })
}
