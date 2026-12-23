import { Download, Trash2, Users } from 'lucide-react'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { useEffect, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { PageHeader } from '@/components/page'
import { isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { download } from '@/lib/download'
import { plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Person, personsExportUrl, usePersons } from './api'
import { DeletePersons } from './person-actions'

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
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [deleting, setDeleting] = useState(false)
  // What is not in the list any more must not be deleted unseen.
  const shown = persons.rows ?? []
  const ids = shown.map(({ uuid }) => uuid).filter((id) => chosen.has(id))
  const columns: Column<Person>[] = [
    ...COLUMNS,
    {
      id: 'choose',
      header: 'Select',
      hideHeader: true,
      align: 'right',
      width: '3rem',
      cell: ({ uuid, name }) => (
        // Above the link of the row, also around the box: a near miss must not open the person.
        <div className="relative z-1 -mx-3 -my-1.5 flex justify-end px-3 py-1.5">
          <Checkbox
            label={<span className="sr-only">Select {name}</span>}
            checked={chosen.has(uuid)}
            onChange={(on) => {
              const next = new Set(chosen)
              if (on) next.add(uuid)
              else next.delete(uuid)
              setChosen(next)
            }}
          />
        </div>
      ),
    },
  ]
  const isNarrow = q !== '' || applied.length > 0
  return (
    <>
      <PageHeader
        title="Persons"
        description="Everyone who used your app. Who was first seen most recently comes first."
        actions={
          <Button
            icon={<Download size={14} aria-hidden />}
            onClick={() => download(personsExportUrl(teamId, { search: q, filters: applied }))}
          >
            Export CSV
          </Button>
        }
      />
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
        {ids.length > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
            <span role="status" className="mr-auto">
              {plural(ids.length, 'person')} selected
            </span>
            {ids.length < shown.length && (
              <Button size="sm" onClick={() => setChosen(new Set(shown.map(({ uuid }) => uuid)))}>
                Select all {shown.length} in the list
              </Button>
            )}
            <Button size="sm" onClick={() => setChosen(new Set())}>
              Select none
            </Button>
            <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(true)}>
              Delete
            </Button>
          </div>
        )}
        <DataTable
          label="Persons"
          columns={columns}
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
                icon={<Users size={20} aria-hidden />}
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
      <DeletePersons
        ids={ids}
        open={deleting}
        onClose={() => setDeleting(false)}
        onDeleted={() => setChosen(new Set())}
      />
    </>
  )
}
