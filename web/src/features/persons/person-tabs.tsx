import { useQuery } from '@tanstack/react-query'
import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { AppLink } from '@/components/app-link'
import { LinkButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Panel } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { cohortsQuery } from '@/features/cohorts/api'
import { environmentQuery } from '@/features/settings/api'
import { formatNumber } from '@/lib/format'

import { type Person, type PersonCohort, type PersonGroup, personCohortsQuery, personGroupsQuery } from './api'
import { singularOf } from './group-names'

/** To a page of a feature that has its routes in another folder. */
function PageLink({ path, children }: { path: string; children: ReactNode }) {
  const teamId = useTeamId()
  return (
    <AppLink href={`/project/${teamId}/${path}`} className="font-medium text-accent hover:underline">
      {children}
    </AppLink>
  )
}

/** Says that nothing new is recorded, and where to change it. */
export function RecordingsAreOff() {
  const teamId = useTeamId()
  const isOff = useQuery(environmentQuery(teamId)).data?.session_recording_opt_in === false
  if (!isOff) return null
  return (
    <div className="mb-3">
      <Banner tone="info">
        <span className="flex flex-wrap items-center gap-2">
          <span className="mr-auto">Session recordings are off for this project. Turn them on to see what people do.</span>
          <LinkButton size="sm" to="/project/$teamId/replay/settings" params={{ teamId }}>
            Configure
          </LinkButton>
        </span>
      </Banner>
    </div>
  )
}

export function PersonCohorts({ person }: { person: Person }) {
  const teamId = useTeamId()
  const cohorts = useQuery(personCohortsQuery(teamId, person.uuid))
  // The list of all has their sizes.
  const all = useQuery(cohortsQuery(teamId)).data?.results ?? []
  const columns: Column<PersonCohort>[] = [
    { id: 'name', header: 'Name', cell: ({ id, name }) => <PageLink path={`cohorts/${id}`}>{name}</PageLink>, sortValue: (row) => row.name },
    {
      id: 'count',
      header: 'Users in cohort',
      cell: ({ id }) => {
        const count = all.find((cohort) => cohort.id === id)?.count
        return count === undefined || count === null ? <span className="text-muted">–</span> : formatNumber(count)
      },
    },
    { id: 'kind', header: 'Kind', belowOnPhone: true, cell: (row) => <Badge>{row.is_static ? 'Static' : 'Dynamic'}</Badge> },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={`Cohorts of ${person.name}`}
        columns={columns}
        rows={cohorts.data?.results}
        rowKey={(row) => row.id}
        error={cohorts.error}
        onRetry={() => void cohorts.refetch()}
        empty={<EmptyState title="No cohorts found">This person is in no cohort. Dynamic cohorts are as of their last calculation.</EmptyState>}
      />
    </div>
  )
}

export function PersonGroups({ person }: { person: Person }) {
  const teamId = useTeamId()
  const groups = useQuery(personGroupsQuery(teamId, person.uuid))
  const types = useGroupTypes(teamId)
  const typeOf = (index: number) => {
    const type = types.data?.find((item) => item.group_type_index === index)
    return type ? singularOf(type) : `Type ${index}`
  }
  const columns: Column<PersonGroup>[] = [
    { id: 'type', header: 'Type', cell: (row) => <Badge>{typeOf(row.group_type_index)}</Badge>, sortValue: (row) => typeOf(row.group_type_index) },
    {
      id: 'name',
      header: 'Group',
      cell: ({ group_type_index: index, group_key: key, name }) => <PageLink path={`groups/${index}/${encodeURIComponent(key)}`}>{name}</PageLink>,
      sortValue: (row) => row.name,
    },
    { id: 'seen', header: 'Last event', belowOnPhone: true, cell: (row) => <TimeAgo value={row.last_seen} />, sortValue: (row) => row.last_seen },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={`Groups of ${person.name}`}
        columns={columns}
        rows={groups.data?.results}
        rowKey={(row) => `${row.group_type_index} ${row.group_key}`}
        error={groups.error}
        onRetry={() => void groups.refetch()}
        empty={<EmptyState title="No related groups found">No event of the last 90 days has a group.</EmptyState>}
      />
    </div>
  )
}

const IDS: Column<string>[] = [
  { id: 'id', header: 'Distinct ID', cell: (id) => <span className="font-mono text-xs wrap-anywhere">{id}</span> },
  { id: 'copy', header: 'Copy', hideHeader: true, align: 'right', width: '4rem', cell: (id) => <CopyButton text={id} label="Copy ID" /> },
]

export function PersonIds({ person, action }: { person: Person; action?: ReactNode }) {
  const ids = person.distinct_ids
  return (
    <Panel flush title="Distinct IDs" description="Every ID under which your app sent events of this person." {...(action !== undefined && { actions: action })}>
      <DataTable label={`Distinct IDs of ${person.name}`} columns={IDS} rows={ids} rowKey={(id) => id} {...(ids.length > 200 && { height: '32rem' })} />
    </Panel>
  )
}
