import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Pencil, Tag, Tags } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { useGroupTypes } from '@/components/property-filter/api'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TEXT_LINK } from '@/features/auth/layout'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'

import { definitionTagsQuery, type PropertyDefinition, type PropertyOwner, usePropertyList } from './api'
import { DefinitionIcon, DefinitionName, labelOf, TagList, TypeBadge } from './definition-name'
import { DefinitionPanel } from './definition-panel'
import { type Owner, OWNERS } from './routes'
import { isVerified, StatusSelect } from './status-select'
import { DefinitionTabs } from './tabs-nav'
import { TagSelect } from './tag-select'
import { useSearchText } from '@/lib/search-text'

const route = getRouteApi('/signed-in/project/$teamId/data-management/properties')
const SEARCH = 'property-search'

const usageOf = (owner: PropertyOwner) =>
  [
    'SELECT arrayJoin(JSONExtractKeys(properties)) AS property_key, count()',
    ...(owner === 'person' ? ['FROM persons'] : ['FROM events', 'WHERE timestamp > now() - INTERVAL 1 DAY']),
    'GROUP BY property_key',
    'ORDER BY count() DESC',
  ].join('\n')

export function PropertyDefinitionsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { q, of, status, tags = [], order } = search
  const change = (next: Partial<typeof search>) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const [text, setText] = useSearchText(q, (next) => change({ q: next }))
  useListMemory({
    key: 'property-definitions',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['q', 'of', 'status', 'tags', 'order'],
  })
  useShortcut('mod+alt+f', 'Search', () => document.getElementById(SEARCH)?.focus())
  const [editing, setEditing] = useState<PropertyDefinition | null>(null)
  const types = useGroupTypes(teamId).data ?? []
  const isGroup = of !== undefined && /^\d$/.test(of)
  const owner: PropertyOwner = isGroup ? 'group' : of === 'person' || of === 'session' ? of : 'event'
  const properties = usePropertyList(teamId, {
    search: q ?? '',
    owner,
    groupTypeIndex: isGroup ? Number(of) : null,
    verified: isVerified(status),
    tags,
    ordering: order ?? null,
  })
  const known = useQuery(definitionTagsQuery(teamId, 'property_definitions'))
  // Those of sessions are made by the server, so there is nothing to change.
  const isFixed = owner === 'session'
  const isFiltered = q !== undefined || status !== undefined || tags.length > 0
  const columns: Column<PropertyDefinition>[] = [
    { id: 'icon', header: 'Kind', hideHeader: true, width: '2rem', cell: (item) => <DefinitionIcon kind="property_definitions" item={item} /> },
    {
      id: 'name',
      header: 'Name',
      cell: (item) =>
        isFixed ? (
          <span className="font-medium">{labelOf('property_definitions', item.name, owner)}</span>
        ) : (
          <DefinitionName kind="property_definitions" item={item} owner={owner} />
        ),
      // The server sorts. This only makes the title a button.
      ...(!isFixed && { sortValue: (item: PropertyDefinition) => item.name }),
    },
    { id: 'type', header: 'Type', belowOnPhone: true, cell: (item) => <TypeBadge type={item.property_type} /> },
    { id: 'tags', header: 'Tags', belowOnPhone: true, cell: (item) => item.tags.length > 0 && <TagList tags={item.tags} /> },
    ...(isFixed
      ? []
      : [
          {
            id: 'actions',
            header: 'Actions',
            hideHeader: true,
            align: 'right' as const,
            cell: (item: PropertyDefinition) => (
              <IconButton size="sm" label={`Edit ${item.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(item)} />
            ),
          },
        ]),
  ]
  const owners: { value: Owner | 'event'; label: string }[] = [
    { value: 'event', label: 'Event properties' },
    { value: 'person', label: 'Person properties' },
    ...types.flatMap((type) => {
      const value = OWNERS.find((one) => one === String(type.group_type_index))
      return value ? [{ value, label: `${type.name_singular ?? type.group_type} properties` }] : []
    }),
    { value: 'session', label: 'Session properties' },
  ]
  return (
    <>
      <DefinitionTabs />
      <SceneHeader
        name="Property definitions"
        description="Properties are additional fields you can configure to be sent along with an event capture."
        canEdit={false}
        icon={<Tag size={20} aria-hidden />}
      />
      {(owner === 'event' || owner === 'person') && (
        <div className="mb-3">
          <Banner>
            Looking for {owner === 'person' ? 'person ' : ''}property usage statistics?{' '}
            <Link to="/project/$teamId/sql" params={{ teamId }} search={{ q: usageOf(owner) }} className={TEXT_LINK}>
              Query with SQL
            </Link>
          </Banner>
        </div>
      )}
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-60 flex-1">
          <Input id={SEARCH} type="search" aria-label="Search for properties" placeholder="Search for properties" value={text} onValueChange={setText} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Select
            inline
            aria-label="Whose properties"
            options={owners}
            value={of ?? 'event'}
            onChange={(next) => {
              setEditing(null)
              change({ of: next === 'event' ? undefined : next })
            }}
          />
          {!isFixed && (
            <>
              <span aria-hidden>Tags:</span>
              <TagSelect tags={known.data} value={tags} onChange={(next) => change({ tags: next.length > 0 ? next : undefined })} />
              <span aria-hidden>Status:</span>
              <StatusSelect value={status} onChange={(next) => change({ status: next })} />
            </>
          )}
        </div>
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Properties"
          columns={columns}
          rows={properties.rows}
          rowKey={(item) => item.id}
          selectedKey={editing?.id ?? null}
          sort={order && { column: 'name', descending: order === '-name' }}
          onSortChange={({ descending }) => change({ order: descending ? '-name' : 'name' })}
          error={properties.error}
          onRetry={properties.refetch}
          more={properties.more}
          empty={
            isFiltered ? (
              <EmptyState title="No property definitions">Nothing fits this search and these filters.</EmptyState>
            ) : (
              <EmptyState icon={<Tags size={20} aria-hidden />} title="No property definitions">
                They are listed here after your app has sent them.
              </EmptyState>
            )
          }
        />
      </div>
      <DefinitionPanel kind="property_definitions" item={editing} onClose={() => setEditing(null)} />
    </>
  )
}
