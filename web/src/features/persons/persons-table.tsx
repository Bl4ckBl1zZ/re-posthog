import { useQuery } from '@tanstack/react-query'
import { Download, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import type { QueryAnswer, QueryNode } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { BulkBar } from '@/components/bulk-bar'
import { Button, IconButton } from '@/components/button'
import type { PropertyFilter } from '@/components/property-filter'
import { PickBox } from '@/components/switch'
import { SaveAsCohort } from '@/features/cohorts/save-as-cohort'
import { IdCell } from '@/features/events/cells'
import { codeOf, propertyIn } from '@/features/events/explore'
import { PERSON_COLUMNS } from '@/features/events/kinds'
import type { ReadyView } from '@/features/events/view-picker'
import type { ViewContext } from '@/features/events/views'
import { download } from '@/lib/download'

import { fetchPersons, IMPORTANT_COLUMNS, peopleKey, type Person, personsExportUrl, usePersons } from './api'
import { bestId } from './names'
import { type Lookup, PeopleTable, type PeopleSource } from './people-table'
import { DeletePersons } from './person-actions'
import { PersonName } from './person-card'
import type { PeopleSearch } from './search'

export const PERSON_DEFAULTS = ['person_display_name', 'id', 'created_at']
const LAST_SEEN = 'last_seen -- Last seen'
const READY: ReadyView[] = [
  { name: 'Standard view', state: { columns: PERSON_DEFAULTS, filters: {}, order_by: null } },
  { name: 'With last seen', state: { columns: [...PERSON_DEFAULTS, LAST_SEEN], filters: {}, order_by: null } },
]

function valueOf(person: Person, code: string): unknown {
  switch (code) {
    case 'person_display_name':
      return person.name
    case 'id':
    case 'uuid':
      return person.uuid
    case 'created_at':
      return person.created_at
    case 'is_identified':
      return person.is_identified
    case 'distinct_id':
      return bestId(person.distinct_ids) ?? null
    case 'distinct_ids':
      return person.distinct_ids
  }
  const property = propertyIn(code)
  return property?.kind === 'event' ? (person.properties[property.key] ?? null) : undefined
}

/** Only for the rows that are there: over all persons, a sum or a last event would read everything. */
function lookUp(codes: string[], ids: string[]): Lookup[] {
  const own = codes.filter((code) => code !== 'last_seen')
  const node = (query: string): QueryNode => ({ kind: 'HogQLQuery', query, values: { ids } })
  return [
    ...(own.length > 0 ? [{ codes: own, node: node(`SELECT toString(id), ${own.join(', ')} FROM persons WHERE id IN {ids} LIMIT ${ids.length}`) }] : []),
    ...(own.length < codes.length
      ? [
          {
            codes: ['last_seen'],
            node: node(`SELECT toString(person_id) AS person, max(timestamp) FROM events WHERE person_id IN {ids} AND timestamp > now() - INTERVAL 90 DAY GROUP BY person LIMIT ${ids.length}`),
          },
        ]
      : []),
  ]
}

/** How many persons a project has. */
export const usePersonCount = (teamId: number, enabled = true) =>
  useQuery({
    queryKey: [...peopleKey(teamId), 'count'],
    queryFn: async ({ signal }) => {
      const body = { query: { kind: 'HogQLQuery', query: 'SELECT count() FROM persons' } }
      return (await request<QueryAnswer<[number][]>>('POST', environmentPath(teamId, 'query/'), { body, signal })).results[0]?.[0]
    },
    enabled,
    staleTime: 5 * 60_000,
    retry: false,
  }).data

interface PersonsTableProps {
  search: PeopleSearch
  onChange: (change: Partial<PeopleSearch>) => void
  context?: ViewContext
  label?: string
  /** Always count, such as `{ type: 'cohort', … }` for the persons of one cohort. */
  scope?: readonly PropertyFilter[]
  /** Instead of the button that deletes a person. */
  rowActions?: (person: Person) => ReactNode
  /** Boxes to delete several persons at once. */
  canSelect?: boolean
  empty: ReactNode
}

/** Persons with columns, order, filters, views and files. Also for the persons of a cohort. */
export function PersonsTable({ search, onChange, context = 'persons', label = 'Persons', scope = [], rowActions, canSelect = false, empty }: PersonsTableProps) {
  const teamId = useTeamId()
  const q = search.q ?? ''
  const filters = [...scope, ...(search.filters ?? [])]
  const order = search.sort === undefined ? null : `${codeOf(search.sort)} ${search.ascending ? 'ASC' : 'DESC'}`
  const pages = usePersons(teamId, q, filters, order)
  const count = usePersonCount(teamId, scope.length === 0)
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [deleting, setDeleting] = useState<{ ids: string[]; name?: string } | null>(null)
  // What is not in the list any more must not be deleted unseen.
  const shown = pages.rows ?? []
  const ids = shown.map(({ uuid }) => uuid).filter((id) => chosen.has(id))
  const choose = (id: string, on: boolean) => {
    const next = new Set(chosen)
    if (on) next.add(id)
    else next.delete(id)
    setChosen(next)
  }
  const source: PeopleSource<Person> = {
    noun: 'person',
    nouns: 'persons',
    idOf: ({ uuid }) => uuid,
    valueOf,
    lookUp,
    fetchAll: async (signal) => {
      const { persons, hasMore } = await fetchPersons(teamId, q, filters, order, signal)
      return { rows: persons, hasMore }
    },
    toObject: ({ uuid, name, distinct_ids, is_identified, created_at, properties }) => ({ id: uuid, name, distinct_ids, is_identified, created_at, ...Object.fromEntries(Object.entries(properties).map(([key, value]) => [`properties.${key}`, value])) }),
  }
  const file = (columns?: readonly string[]) => download(personsExportUrl(teamId, { search: q, filters, columns }))
  return (
    <>
      <PeopleTable
        label={label}
        context={context}
        kind={PERSON_COLUMNS}
        source={source}
        pages={pages}
        search={search}
        onChange={onChange}
        defaults={PERSON_DEFAULTS}
        usual={{ column: 'created_at', ascending: false }}
        placeholder="Search by email, person ID or distinct ID"
        filterGroups={['person_properties', 'cohorts', 'sql']}
        toFilter={(key, value) => ({ type: 'person', key, operator: 'exact', value: [value] })}
        count={count}
        ready={READY}
        renderCell={(person, code) => {
          if (code === 'person_display_name') return <PersonName person={{ id: person.uuid, distinctId: bestId(person.distinct_ids) ?? '', properties: person.properties }} />
          if (code === 'id' || code === 'uuid') return <IdCell id={person.uuid} />
          if (code === 'distinct_id') return <IdCell id={bestId(person.distinct_ids) ?? ''} />
          if (code === 'is_identified') return <Badge>{person.is_identified ? 'Identified' : 'Anonymous'}</Badge>
          return undefined
        }}
        rowActions={
          rowActions ??
          (({ uuid, name }) => (
            <IconButton size="sm" label={`Delete ${name}`} icon={<Trash2 size={14} className="text-danger" aria-hidden />} onClick={() => setDeleting({ ids: [uuid], name })} />
          ))
        }
        lead={
          canSelect
            ? {
                header: (
                  <PickBox
                    label="Select all persons in the list"
                    checked={ids.length > 0 && ids.length === shown.length}
                    onChange={(on) => setChosen(new Set(on ? shown.map(({ uuid }) => uuid) : []))}
                  />
                ),
                cell: ({ uuid, name }) => <PickBox label={`Select ${name}`} checked={chosen.has(uuid)} onChange={(on) => choose(uuid, on)} />,
              }
            : undefined
        }
        above={
          canSelect && (
            <BulkBar count={ids.length} onClear={() => setChosen(new Set())}>
              <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting({ ids })}>
                Delete
              </Button>
            </BulkBar>
          )
        }
        extra={<SaveAsCohort teamId={teamId} query={cohortQuery(q, filters)} />}
        exports={[
          {
            label: 'Export all persons as CSV',
            icon: <Download size={14} aria-hidden />,
            separator: true,
            items: [
              { label: 'Important columns', onSelect: () => file(IMPORTANT_COLUMNS) },
              { label: 'All columns', onSelect: () => file() },
            ],
          },
        ]}
        empty={empty}
      />
      <DeletePersons
        ids={deleting?.ids ?? []}
        {...(deleting?.name !== undefined && { name: deleting.name })}
        open={deleting !== null}
        onClose={() => setDeleting(null)}
        onDeleted={() => setChosen(new Set())}
      />
    </>
  )
}

/** The persons of the list as SQL, which a cohort keeps. */
export function cohortQuery(search: string, filters: readonly PropertyFilter[]): QueryNode {
  const pattern = `%${search.replace(/[\\%_]/g, '\\$&')}%`
  const term = search === '' ? '' : ' AND (toString(id) = {search} OR properties.email ILIKE {pattern} OR properties.name ILIKE {pattern})'
  return {
    kind: 'HogQLQuery',
    query: `SELECT id AS person_id FROM persons WHERE {filters}${term}`,
    filters: { properties: [...filters] },
    ...(term !== '' && { values: { search, pattern } }),
  }
}
