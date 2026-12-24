import { useQueryClient } from '@tanstack/react-query'
import { UserMinus } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { EmptyState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { Section } from '@/features/definitions/section'
import { peopleKey, type Person } from '@/features/persons/api'
import { PersonsTable } from '@/features/persons/persons-table'
import type { PeopleSearch } from '@/features/persons/search'
import { formatNumber } from '@/lib/format'

import { type Cohort, removeMember } from './api'
import { membersFilter } from './links'

/** Who is in the cohort: the list of persons, with its columns, filters, views and files. */
export function CohortPersons({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [search, setSearch] = useState<PeopleSearch>({})
  const [removing, setRemoving] = useState<Person | null>(null)
  // After a calculation, others can be in it.
  const calculated = useRef(cohort.last_calculation)
  useEffect(() => {
    if (calculated.current === cohort.last_calculation) return
    calculated.current = cohort.last_calculation
    void client.invalidateQueries({ queryKey: [...peopleKey(teamId), 'list'] })
  }, [client, teamId, cohort.last_calculation])
  const remove = useMutation({
    mutationFn: ({ uuid }: Person) => removeMember(teamId, cohort.id, uuid),
    onSuccess: async () => {
      setRemoving(null)
      toast.success('Person removed from cohort')
      await client.invalidateQueries({ queryKey: ['cohorts', teamId] })
      await client.invalidateQueries({ queryKey: [...peopleKey(teamId), 'list'] })
    },
  })
  const isWaiting = !cohort.is_static && cohort.last_calculation === null && cohort.last_error_message === null
  const count = cohort.count !== null && !cohort.is_calculating ? ` (${formatNumber(cohort.count)})` : ''
  return (
    <Section title={`Persons in this cohort${count}`}>
      {isWaiting ? (
        <LoadingState label="We're calculating the cohort. It should be ready in a few minutes." />
      ) : (
        <PersonsTable
          context="cohort-persons"
          scope={[membersFilter(cohort.id)]}
          search={search}
          onChange={(change) => setSearch((before) => ({ ...before, ...change }))}
          // The usual button deletes the person. Nobody can be taken out of a dynamic cohort.
          rowActions={(person) =>
            cohort.is_static && (
              <IconButton size="sm" label={`Remove ${person.name} from cohort`} icon={<UserMinus size={14} aria-hidden />} onClick={() => setRemoving(person)} />
            )
          }
          empty={
            <EmptyState title="There are no matching persons for this cohort">
              {cohort.is_static ? 'Add users, or search for something else.' : 'Try adjusting your matching criteria or search to see more results.'}
            </EmptyState>
          }
        />
      )}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => {
          if (open) return
          remove.reset()
          setRemoving(null)
        }}
        title="Remove person from cohort"
        confirmLabel="Remove"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => removing && remove.mutate(removing)}
      >
        Are you sure you want to remove <strong>{removing?.name}</strong> from this cohort?
      </ConfirmDialog>
    </Section>
  )
}
