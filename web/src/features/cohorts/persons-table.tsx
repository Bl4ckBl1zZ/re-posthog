import { useQueryClient } from '@tanstack/react-query'
import { Download, UserMinus } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import type { PropertyFilter } from '@/components/property-filter'
import { EmptyState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Section, TableBox } from '@/features/definitions/section'
import { peopleKey, type Person, personsExportUrl, usePersons } from '@/features/persons/api'
import { PersonName } from '@/features/persons/person-card'
import { download } from '@/lib/download'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Cohort, removeMember } from './api'
import { membersFilter } from './links'

/** Who is in the cohort, with a search and filters over them. */
export function PersonsTable({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [search, setSearch] = useState('')
  const [filters, setFilters] = useState<PropertyFilter[]>([])
  const [removing, setRemoving] = useState<Person | null>(null)
  const settled = useSettled(search.trim())
  const applied = [membersFilter(cohort.id), ...filters]
  const persons = usePersons(teamId, settled, applied)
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
  const columns: Column<Person>[] = [
    {
      id: 'name',
      header: 'Person',
      cell: (person) => <PersonName person={{ id: person.uuid, distinctId: person.distinct_ids[0] ?? '', properties: person.properties }} />,
    },
    {
      id: 'distinct_ids',
      header: 'ID',
      belowOnPhone: true,
      cell: (person) => <span className="font-mono text-xs wrap-anywhere">{person.distinct_ids[0] ?? '–'}</span>,
    },
    { id: 'created_at', header: 'First seen', belowOnPhone: true, cell: (person) => <TimeAgo value={person.created_at} /> },
  ]
  if (cohort.is_static) {
    columns.push({
      id: 'remove',
      header: 'Remove',
      hideHeader: true,
      align: 'right',
      width: '3rem',
      cell: (person) => (
        <IconButton size="sm" label={`Remove ${person.name} from cohort`} icon={<UserMinus size={14} aria-hidden />} onClick={() => setRemoving(person)} />
      ),
    })
  }
  const isWaiting = !cohort.is_static && cohort.last_calculation === null && cohort.last_error_message === null
  const count = cohort.count !== null && !cohort.is_calculating ? ` (${formatNumber(cohort.count)})` : ''
  return (
    <Section title={`Persons in this cohort${count}`}>
      {isWaiting ? (
        <LoadingState label="We're calculating the cohort. It should be ready in a few minutes." />
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-2">
            <div className="w-full sm:w-72">
              <Input type="search" aria-label="Search for persons" placeholder="Search by email, name, person ID or distinct ID" value={search} onValueChange={setSearch} />
            </div>
            <div className="min-w-0 flex-1">
              <FilterBar groups={['person_properties', 'cohorts']} filters={filters} onChange={setFilters} />
            </div>
            <Button
              size="sm"
              icon={<Download size={14} aria-hidden />}
              onClick={() => download(personsExportUrl(teamId, { search: settled, filters: applied }))}
            >
              Export CSV
            </Button>
          </div>
          <TableBox>
            <DataTable
              label="Persons"
              columns={columns}
              rows={persons.rows}
              rowKey={(person) => person.uuid}
              error={persons.error}
              onRetry={persons.refetch}
              more={persons.more}
              empty={
                <EmptyState title="There are no matching persons for this cohort">
                  {cohort.is_static ? 'Add users, or search for something else.' : 'Try adjusting your matching criteria or search to see more results.'}
                </EmptyState>
              }
            />
          </TableBox>
        </>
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
