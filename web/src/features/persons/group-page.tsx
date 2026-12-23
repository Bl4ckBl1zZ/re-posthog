import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, linkOptions } from '@tanstack/react-router'

import { useQueryRun } from '@/api/query'
import { ApiError } from '@/api/request'
import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { PageHeader } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { QueryView } from '@/components/query-view'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'

import { type Group, groupQuery, setGroupProperty, unsetGroupProperty } from './api'
import { EventList } from './event-list'
import { groupName, pluralOf, singularOf } from './group-names'
import { PropertyList } from './property-list'

const route = getRouteApi('/signed-in/project/$teamId/groups/$index/$groupKey')

export function GroupPage() {
  const teamId = useTeamId()
  const { index, groupKey } = route.useParams()
  const group = useQuery(groupQuery(teamId, index, groupKey))
  if (group.data) return <Loaded key={`${index} ${groupKey}`} group={group.data} />
  if (group.error instanceof ApiError && group.error.status === 404) {
    return (
      <EmptyState
        isPage
        title="This group does not exist"
        action={
          <LinkButton to="/project/$teamId/groups/$index" params={{ teamId, index }}>
            All groups
          </LinkButton>
        }
      />
    )
  }
  if (group.error) return <ErrorState isPage error={group.error} onRetry={() => void group.refetch()} />
  return <LoadingState />
}

function Loaded({ group }: { group: Group }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { group_type_index: index, group_key: key } = group
  const { tab = 'properties' } = route.useSearch()
  const navigate = route.useNavigate()
  const type = useGroupTypes(teamId).data?.find((item) => item.group_type_index === index)
  const name = groupName(group)
  const keep = (next: Group) => client.setQueryData(groupQuery(teamId, index, key).queryKey, next)
  return (
    <>
      <PageHeader
        title={name}
        back={
          <Link to="/project/$teamId/groups/$index" params={{ teamId, index }} className="hover:text-text hover:underline">
            {type ? pluralOf(type) : 'Groups'}
          </Link>
        }
        description={
          <>
            {type ? singularOf(type) : 'Group'}, first seen <TimeAgo value={group.created_at} />
          </>
        }
      />
      <div className="mb-4 max-w-md">
        <CopyField value={key} label="group key" />
      </div>
      <Tabs
        label="About this group"
        value={tab}
        onChange={(next) => void navigate({ search: { tab: next }, replace: true })}
        tabs={[
          {
            value: 'properties',
            label: 'Properties',
            content: (
              <PropertyList
                label={`Properties of ${name}`}
                properties={group.group_properties}
                onSet={(property, value) => setGroupProperty(teamId, index, key, property, value).then(keep)}
                onUnset={(property) => unsetGroupProperty(teamId, index, key, property).then(keep)}
              />
            ),
          },
          {
            value: 'events',
            label: 'Events',
            content: (
              <EventList
                label={`Events of ${name}`}
                scope={{
                  fixedProperties: [
                    { type: 'group', key: '$group_key', group_type_index: index, value: key, operator: 'exact' },
                  ],
                }}
              />
            ),
          },
          { value: 'people', label: 'People', content: <GroupPeople index={index} group={key} name={name} /> },
        ]}
      />
    </>
  )
}

type PersonRow = [id: string, email: string | null, name: string | null, distinctId: string, lastSeen: string, events: number]

/** Everyone with an event of this group. */
function GroupPeople({ index, group, name }: { index: number; group: string; name: string }) {
  const teamId = useTeamId()
  const run = useQueryRun<PersonRow[]>(teamId, {
    query: {
      kind: 'HogQLQuery',
      // `person.properties` would read the properties of every person of the project.
      query: `SELECT toString(seen.person), p.email, p.name, seen.id, seen.last, seen.events FROM (
                SELECT person_id AS person, argMax(distinct_id, timestamp) AS id, max(timestamp) AS last, count() AS events
                FROM events WHERE $group_${index} = {key} AND timestamp > now() - INTERVAL 90 DAY
                GROUP BY person ORDER BY last DESC LIMIT 500
              ) AS seen LEFT JOIN (
                SELECT id, properties.email AS email, properties.name AS name FROM persons WHERE id IN (
                  SELECT person_id FROM events WHERE $group_${index} = {key} AND timestamp > now() - INTERVAL 90 DAY)
              ) AS p ON p.id = seen.person ORDER BY seen.last DESC`,
      values: { key: group },
    },
  })
  const columns: Column<PersonRow>[] = [
    { id: 'name', header: 'Person', cell: ([, email, own, id]) => <span className="font-medium wrap-anywhere">{email || own || id}</span> },
    { id: 'seen', header: 'Last seen', belowOnPhone: true, cell: (row) => <TimeAgo value={row[4]} />, sortValue: (row) => row[4] },
    { id: 'events', header: 'Events', align: 'right', cell: (row) => row[5].toLocaleString('en'), sortValue: (row) => row[5] },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <QueryView run={run}>
        {({ results }) => (
          <DataTable
            label={`People of ${name}`}
            columns={columns}
            rows={results}
            rowKey={(row) => row[0]}
            rowLink={(row) =>
              linkOptions({ to: '/project/$teamId/persons/$personId', params: { teamId, personId: row[0] } })
            }
            empty={<EmptyState title="Nobody">No events of this group in the last 90 days.</EmptyState>}
          />
        )}
      </QueryView>
    </div>
  )
}
