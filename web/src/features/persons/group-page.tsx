import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { Building2 } from 'lucide-react'
import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { ApiError } from '@/api/request'
import { StarButton, useRecent } from '@/app/star'
import { useTeamId } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Panel } from '@/components/page'
import type { PropertyFilter } from '@/components/property-filter'
import { useGroupTypes } from '@/components/property-filter/api'
import { QueryView } from '@/components/query-view'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { History } from '@/features/discussion'
import { RecordingsFor } from '@/features/replay/recordings-list'

import { type Group, groupQuery, setGroupProperty, unsetGroupProperty } from './api'
import { EventsOf } from './events-of'
import { FlagsOf } from './flags-of'
import { groupName, pluralOf, singularOf } from './group-names'
import { PersonName } from './person-card'
import { RecordingsAreOff } from './person-tabs'
import { PropertiesTable } from './properties-table'

const route = getRouteApi('/signed-in/project/$teamId/groups/$index/$groupKey')
const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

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

const quote = (text: string) => `'${text.replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'`

function Loaded({ group }: { group: Group }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { group_type_index: index, group_key: key } = group
  const { tab = 'overview', ...search } = route.useSearch()
  const navigate = route.useNavigate()
  const type = useGroupTypes(teamId).data?.find((item) => item.group_type_index === index)
  const one = type ? singularOf(type) : 'group'
  const name = groupName(group)
  useRecent('group', `${index}:${key}`, name)
  const keep = (next: Group) => client.setQueryData(groupQuery(teamId, index, key).queryKey, next)
  const own: PropertyFilter = { type: 'group', key: '$group_key', group_type_index: index, value: key, operator: 'exact' }
  const show = (next: typeof tab) => void navigate({ search: { tab: next } })
  const properties = (isWhole: boolean) => (
    <PropertiesTable
      tools={isWhole}
      embedded={!isWhole}
      kind="group"
      label={`Properties of ${name}`}
      properties={group.group_properties}
      onSet={(property, value) => setGroupProperty(teamId, index, key, property, value).then(keep)}
      onUnset={(property) => unsetGroupProperty(teamId, index, key, property).then(keep)}
    />
  )
  return (
    <>
      <SceneHeader
        name={name}
        icon={<Building2 size={20} aria-hidden />}
        back={
          <BackLink to={`/project/$teamId/groups/${index}`} memoryKey={`groups:${index}`}>
            {type ? capital(pluralOf(type)) : 'Groups'}
          </BackLink>
        }
        actions={<StarButton type="group" ref={`${index}:${key}`} name={name} href={`groups/${index}/${encodeURIComponent(key)}`} />}
      >
        <div className="flex flex-wrap items-center gap-x-5 gap-y-1">
          <span>
            <span className="text-muted">Type:</span> {one}
          </span>
          <span className="flex min-w-0 items-center gap-1">
            <span className="text-muted">Key:</span>
            <span className="max-w-80 truncate font-mono text-xs" title={key}>
              {key}
            </span>
            <CopyButton text={key} label="Copy group key" />
          </span>
          <span>
            <span className="text-muted">First seen:</span> <TimeAgo value={group.created_at} />
          </span>
        </div>
      </SceneHeader>
      <Tabs
        label="About this group"
        value={tab}
        onChange={show}
        tabs={[
          {
            value: 'overview',
            label: 'Overview',
            content: (
              <div className="grid items-start gap-4 xl:grid-cols-2">
                <Panel
                  flush
                  title={`${capital(one)} properties`}
                  actions={
                    <Button size="sm" onClick={() => show('properties')}>
                      View all
                    </Button>
                  }
                >
                  <div className="max-h-128 overflow-y-auto">{properties(false)}</div>
                </Panel>
                <Panel
                  flush
                  title="Related people"
                  actions={
                    <Button size="sm" onClick={() => show('people')}>
                      View all
                    </Button>
                  }
                >
                  <Related index={index} group={key} label={`People of ${name}`} most={10} onlyPeople />
                </Panel>
              </div>
            ),
          },
          { value: 'properties', label: 'Properties', content: properties(true) },
          {
            value: 'events',
            label: 'Events',
            content: (
              <EventsOf
                label={`Events of ${name}`}
                context="group-events"
                search={search}
                onChange={(next) => void navigate({ search: (before) => ({ ...before, ...next }) })}
                scope={{ fixedProperties: [own] }}
                scopeSql={[`$group_${index} = ${quote(key)}`]}
                // As in the tab of the recordings.
                replay={{ properties: [{ type: 'event_metadata', key: `$group_${index}`, operator: 'exact', value: [key] }] }}
              />
            ),
          },
          {
            value: 'recordings',
            label: 'Recordings',
            content: (
              <>
                <RecordingsAreOff />
                <RecordingsFor filter={{ group: { type: index, key } }} />
              </>
            ),
          },
          {
            value: 'people',
            label: 'Related people & groups',
            content: (
              <div className="rounded-lg border border-line bg-surface">
                <Related index={index} group={key} label={`People and groups of ${name}`} />
              </div>
            ),
          },
          {
            value: 'flags',
            label: 'Feature flags',
            content: <FlagsOf label={`Feature flags of ${name}`} distinctIds={[key]} groups={type && { [type.group_type]: key }} />,
          },
          {
            value: 'history',
            label: 'History',
            content: (
              <div className="flex flex-col gap-3">
                <Banner tone="info">This page only shows changes made by users in this app. Automatic changes from the API aren&apos;t shown here.</Banner>
                <History scope="Group" itemId={`${index}:${key}`} />
              </div>
            ),
          },
        ]}
      />
    </>
  )
}

type PersonRow = [id: string, distinctId: string, lastSeen: string]
type GroupRow = [string, string, string, string, string, lastSeen: string]
type Related =
  | { kind: 'person'; id: string; distinctId: string; seen: string }
  | { kind: 'group'; index: number; key: string; seen: string }
/** Rows of a page of the list. */
const PAGE = 30
const MOST = 500

/** Everyone, and all other groups, with an event of this group in the last 90 days. */
function Related({ index, group, label, most = PAGE, onlyPeople = false }: { index: number; group: string; label: string; most?: number; onlyPeople?: boolean }) {
  const teamId = useTeamId()
  const types = useGroupTypes(teamId).data ?? []
  const [shown, setShown] = useState(most)
  const recent = `$group_${index} = {key} AND timestamp > now() - INTERVAL 90 DAY`
  const query = (text: string) => ({ query: { kind: 'HogQLQuery', query: text, values: { key: group } } })
  const people = useQueryRun<PersonRow[]>(
    teamId,
    query(`SELECT toString(person_id) AS person, argMax(distinct_id, timestamp) AS id, max(timestamp) AS last FROM events WHERE ${recent} GROUP BY person ORDER BY last DESC LIMIT ${MOST}`),
  )
  const others = useQueryRun<GroupRow[]>(
    teamId,
    onlyPeople || types.length < 2
      ? null
      : query(`SELECT $group_0, $group_1, $group_2, $group_3, $group_4, max(timestamp) AS last FROM events WHERE ${recent} GROUP BY $group_0, $group_1, $group_2, $group_3, $group_4 ORDER BY last DESC LIMIT ${MOST}`),
  )
  const refresh = () => {
    people.refresh()
    others.refresh()
  }
  // One group can stand next to several others, so it comes in many rows.
  const groups = new Map<string, Related>()
  for (const row of others.data?.results ?? []) {
    row.slice(0, 5).forEach((key, at) => {
      if (at !== index && key !== '' && !groups.has(`${at} ${key}`)) groups.set(`${at} ${key}`, { kind: 'group', index: at, key, seen: row[5] })
    })
  }
  const columns: Column<Related>[] = [
    {
      id: 'type',
      header: 'Type',
      width: '10rem',
      cell: (row) => {
        if (row.kind === 'person') return 'Person'
        const type = types.find((item) => item.group_type_index === row.index)
        return type ? capital(singularOf(type)) : `Type ${row.index}`
      },
    },
    {
      id: 'id',
      header: 'ID',
      cell: (row) =>
        row.kind === 'person' ? (
          <PersonName person={{ id: row.id, distinctId: row.distinctId }} />
        ) : (
          <AppLink href={`/project/${teamId}/groups/${row.index}/${encodeURIComponent(row.key)}`} className="hover:text-accent hover:underline">
            {row.key}
          </AppLink>
        ),
    },
    { id: 'seen', header: 'Last seen', belowOnPhone: true, cell: (row) => <TimeAgo value={row.seen} /> },
  ]
  return (
    <QueryView run={{ ...people, refresh }}>
      {({ results }) => {
        const all: Related[] = [...results.map(([id, distinctId, seen]): Related => ({ kind: 'person', id, distinctId, seen })), ...groups.values()]
        return (
          <>
            <DataTable
              label={label}
              columns={columns}
              rows={all.slice(0, shown)}
              rowKey={(row) => (row.kind === 'person' ? row.id : `${row.index} ${row.key}`)}
              empty={<EmptyState title={onlyPeople ? 'No related people found' : 'No related groups found'}>Nobody had an event with this group in the last 90 days.</EmptyState>}
            />
            {others.error && <p className="px-4 py-2 text-danger">Other groups could not be loaded: {others.error.message}</p>}
            {!onlyPeople && all.length > shown && (
              <div className="flex items-center gap-3 border-t border-line px-4 py-2 text-xs text-muted">
                <span>
                  {shown} of {all.length}
                  {results.length === MOST && ' or more'}, by their events of the last 90 days
                </span>
                <Button size="sm" onClick={() => setShown(shown + PAGE)}>
                  Show more
                </Button>
              </div>
            )}
          </>
        )
      }}
    </QueryView>
  )
}
