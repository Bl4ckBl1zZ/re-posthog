import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { useEffect, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { PageHeader } from '@/components/page'
import { isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { useSettled } from '@/lib/use-settled'

import { type Person, usePersons } from './api'

const route = getRouteApi('/signed-in/project/$teamId/persons')

const COLUMNS: Column<Person>[] = [
  { id: 'name', header: 'Person', cell: (person) => <span className="font-medium wrap-anywhere">{person.name}</span> },
  {
    id: 'id',
    header: 'Distinct ID',
    belowOnPhone: true,
    cell: ({ distinct_ids: ids }) => (
      <span className="font-mono text-xs wrap-anywhere">
        {ids[0]}
        {ids.length > 1 && <span className="text-muted"> +{ids.length > 9 ? 'more' : ids.length - 1}</span>}
      </span>
    ),
  },
  { id: 'kind', header: 'Kind', cell: (person) => <Badge>{person.is_identified ? 'Identified' : 'Anonymous'}</Badge> },
  { id: 'created', header: 'First seen', belowOnPhone: true, cell: (person) => <TimeAgo value={person.created_at} /> },
]

export function PersonsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(search.q ?? '')
  // Rows can be unfinished here. Only whole ones are in the address.
  const [filters, setFilters] = useState<PropertyFilter[]>(search.filters ?? [])
  const q = useSettled(text.trim())
  const { filters: applied = [] } = search
  const complete = JSON.stringify(filters.filter(isComplete))
  useEffect(() => {
    const whole = JSON.parse(complete) as PropertyFilter[]
    void navigate({ search: { q: q || undefined, filters: whole.length > 0 ? whole : undefined }, replace: true })
  }, [navigate, q, complete])
  const persons = usePersons(teamId, q, applied)
  const isNarrow = q !== '' || applied.length > 0
  return (
    <>
      <PageHeader title="Persons" description="Everyone who used your app, newest first." />
      <div className="mb-3 flex flex-col items-start gap-2">
        <div className="w-full sm:w-96">
          <Input
            type="search"
            aria-label="Search persons"
            placeholder="Name, e-mail address or whole distinct ID"
            value={text}
            onValueChange={setText}
          />
        </div>
        <PropertyFilterEditor teamId={teamId} filters={filters} onChange={setFilters} types={['person', 'cohort']} />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Persons"
          columns={COLUMNS}
          rows={persons.rows}
          rowKey={(person) => person.uuid}
          rowLink={(person) =>
            linkOptions({ to: '/project/$teamId/persons/$personId', params: { teamId, personId: person.uuid } })
          }
          error={persons.error}
          onRetry={persons.refetch}
          more={persons.more}
          empty={
            isNarrow ? (
              <EmptyState title="Nobody found">Try another search, or remove a filter.</EmptyState>
            ) : (
              <EmptyState
                title="No persons yet"
                action={
                  <LinkButton to="/project/$teamId/settings/install" params={{ teamId }}>
                    How to send events
                  </LinkButton>
                }
              >
                A person appears when your app identifies someone or sets a property.
              </EmptyState>
            )
          }
        />
      </div>
    </>
  )
}
