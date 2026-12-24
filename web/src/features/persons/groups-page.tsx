import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, Navigate } from '@tanstack/react-router'
import { Building2, Pencil } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { type GroupType, useGroupTypes } from '@/components/property-filter/api'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { IdCell } from '@/features/events/cells'
import { codeOf, propertyIn } from '@/features/events/explore'
import { GROUP_COLUMNS } from '@/features/events/kinds'
import { useListMemory } from '@/lib/list-memory'

import { fetchGroups, type Group, groupsKey, renameGroupType, useGroups } from './api'
import { groupName, pluralOf, singularOf } from './group-names'
import { PeopleTable, type PeopleSource } from './people-table'
import { PeopleTabs } from './people-tabs'
import { PEOPLE_KEYS } from './search'

const route = getRouteApi('/signed-in/project/$teamId/groups/$index')

/** Opens the first type, or says how to get one. */
export function AllGroupsPage() {
  const teamId = useTeamId()
  const types = useGroupTypes(teamId)
  const [first] = types.data ?? []
  if (first) {
    return <Navigate to="/project/$teamId/groups/$index" params={{ teamId, index: first.group_type_index }} replace />
  }
  if (types.error) return <ErrorState isPage error={types.error} onRetry={() => void types.refetch()} />
  if (!types.data) return <LoadingState />
  return (
    <>
      <PeopleTabs teamId={teamId} />
      <SceneHeader name="Groups" icon={<Building2 size={20} aria-hidden />} description="Companies, workspaces or anything else that several persons belong to." />
      <Panel>
        <EmptyState icon={<Building2 size={20} aria-hidden />} title="No groups yet">
          They appear once your app calls <code className="font-mono text-xs">posthog.group(&apos;company&apos;, &apos;acme&apos;)</code>.
        </EmptyState>
      </Panel>
    </>
  )
}

const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

export function GroupsPage() {
  const teamId = useTeamId()
  const { index } = route.useParams()
  const types = useGroupTypes(teamId)
  const type = types.data?.find((item) => item.group_type_index === index)
  const [renaming, setRenaming] = useState(false)
  const title = type ? capital(pluralOf(type)) : 'Groups'
  return (
    <>
      <PeopleTabs teamId={teamId} />
      <SceneHeader
        name={title}
        icon={<Building2 size={20} aria-hidden />}
        actions={
          type && (
            <Button icon={<Pencil size={14} aria-hidden />} onClick={() => setRenaming(true)}>
              Rename type
            </Button>
          )
        }
      >
        {type && (
          <p className="max-w-3xl text-muted">
            A catalog of all {pluralOf(type)} for this project. Each was created automatically when an event first referenced &quot;{type.group_type}&quot;.{' '}
            <Link
              to="/project/$teamId/activity/explore"
              params={{ teamId }}
              search={{ filters: [{ type: 'event', key: `$group_${index}`, operator: 'is_set' }] }}
              className="text-accent hover:underline"
            >
              View the source events
            </Link>
          </p>
        )}
      </SceneHeader>
      <GroupList key={`list-${index}`} index={index} title={title} many={type ? pluralOf(type) : 'groups'} one={type ? singularOf(type) : 'group'} />
      {type && <RenameType key={`name-${index}`} type={type} open={renaming} onClose={() => setRenaming(false)} />}
    </>
  )
}

const DEFAULTS = ['name', 'key', 'created_at']

function valueOf(group: Group, code: string): unknown {
  switch (code) {
    case 'name':
      return groupName(group)
    case 'key':
      return group.group_key
    case 'created_at':
      return group.created_at
  }
  const property = propertyIn(code)
  return property?.kind === 'event' ? (group.group_properties[property.key] ?? null) : undefined
}

function GroupList({ index, title, one, many }: { index: number; title: string; one: string; many: string }) {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  useListMemory({ key: `groups:${index}`, search, navigate: (next) => void navigate({ search: next, replace: true }), keep: [...PEOPLE_KEYS] })
  const q = search.q ?? ''
  const filters = search.filters ?? []
  // The name is a property. Those without one come last.
  const order = search.sort === undefined ? null : `${search.sort === 'name' ? 'properties.name' : codeOf(search.sort)} ${search.ascending ? 'ASC' : 'DESC'}`
  const pages = useGroups(teamId, index, q, filters, order)
  const count = useQuery({
    queryKey: [...groupsKey(teamId), 'count', index],
    queryFn: async ({ signal }) => {
      const body = { query: { kind: 'HogQLQuery', query: 'SELECT count() FROM groups WHERE index = {index}', values: { index } } }
      return (await request<QueryAnswer<[number][]>>('POST', environmentPath(teamId, 'query/'), { body, signal })).results[0]?.[0]
    },
    staleTime: 5 * 60_000,
    retry: false,
  }).data
  const source: PeopleSource<Group> = {
    noun: one,
    nouns: many,
    idOf: ({ group_key: key }) => key,
    valueOf,
    lookUp: (codes, keys) => [
      {
        codes,
        node: { kind: 'HogQLQuery', query: `SELECT key, ${codes.join(', ')} FROM groups WHERE index = {index} AND key IN {keys} LIMIT ${keys.length}`, values: { index, keys } },
      },
    ],
    fetchAll: async (signal) => {
      const { groups, hasMore } = await fetchGroups(teamId, index, q, filters, order, signal)
      return { rows: groups, hasMore }
    },
    toObject: (group) => ({
      key: group.group_key,
      name: groupName(group),
      created_at: group.created_at,
      ...Object.fromEntries(Object.entries(group.group_properties).map(([key, value]) => [`properties.${key}`, value])),
    }),
  }
  const isNarrow = q !== '' || filters.length > 0
  return (
    <PeopleTable
      label={title}
      context={`groups:${index}`}
      kind={GROUP_LIST_COLUMNS}
      source={source}
      pages={pages}
      search={search}
      onChange={(change) => void navigate({ search: (before) => ({ ...before, ...change }), replace: Object.keys(change).length === 1 && 'q' in change })}
      defaults={DEFAULTS}
      usual={{ column: 'created_at', ascending: false }}
      placeholder="Search by name or key"
      filterGroups={['group_properties', 'sql']}
      toFilter={(key, value) => ({ type: 'group', key, group_type_index: index, operator: 'exact', value: [value] })}
      count={count}
      renderCell={(group, code) => {
        if (code === 'name') {
          return (
            <Link to="/project/$teamId/groups/$index/$groupKey" params={{ teamId, index, groupKey: group.group_key }} className="font-medium hover:text-accent hover:underline">
              {groupName(group)}
            </Link>
          )
        }
        return code === 'key' ? <IdCell id={group.group_key} /> : undefined
      }}
      empty={
        isNarrow ? (
          <EmptyState title={`No ${many} found`}>Try changing the search or property filters.</EmptyState>
        ) : (
          <EmptyState
            icon={<Building2 size={20} aria-hidden />}
            title={`No ${many} exist because none have been identified`}
            action={
              <LinkButton to="/project/$teamId/settings/install" params={{ teamId }}>
                How to send events
              </LinkButton>
            }
          />
        )
      }
    />
  )
}

/** `name` is no column of the table, but what every group is shown by. */
const GROUP_LIST_COLUMNS = { ...GROUP_COLUMNS, titleOf: (column: string) => (column === 'name' ? 'Name' : GROUP_COLUMNS.titleOf(column)) }

function RenameType({ type, open, onClose }: { type: GroupType; open: boolean; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const rename = useMutation({
    mutationFn: ({ singular, plural }: { singular: string; plural: string }) =>
      renameGroupType(teamId, type.group_type_index, singular.trim() || null, plural.trim() || null),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['group-types', teamId] })
      toast.success('Renamed')
      onClose()
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Rename ${type.group_type}`}
      description="Only how this app calls it. Your code keeps using the same name."
    >
      <Form<{ singular: string; plural: string }> onSubmit={rename.mutate} error={rename.error}>
        <TextField label="One" name="singular" placeholder="Company" defaultValue={type.name_singular ?? ''} />
        <TextField label="Several" name="plural" placeholder="Companies" defaultValue={type.name_plural ?? ''} />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={rename.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
