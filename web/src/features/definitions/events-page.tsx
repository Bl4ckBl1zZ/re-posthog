import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { AppWindow, ChevronDown, CirclePlay, Pencil, Plus, Tags } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { BulkBar } from '@/components/bulk-bar'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { TEXT_LINK } from '@/features/auth/layout'
import { plural } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'

import { type BulkChange, changeDefinitions, definitionTagsQuery, type EventDefinition, useEventDefinitions } from './api'
import { BulkTagsDialog } from './bulk-tags-dialog'
import { CreateEventDialog } from './create-event-dialog'
import { DefinitionIcon, DefinitionName, TagList } from './definition-name'
import { DefinitionPanel } from './definition-panel'
import { TopProperties } from './event-properties'
import { refreshDefinitions } from './refresh'
import type { EventType } from './routes'
import { Seen } from './seen'
import { isVerified, StatusSelect } from './status-select'
import { DefinitionTabs } from './tabs-nav'
import { TagSelect } from './tag-select'
import { useSearchText } from '@/lib/search-text'

const route = getRouteApi('/signed-in/project/$teamId/data-management/events')
const SEARCH = 'event-search'

const TYPES = [
  { value: 'all', label: 'All events' },
  { value: 'event_custom', label: 'Custom events' },
  { value: 'event_posthog', label: 'Default events' },
] as const

/** How often each event came in the last day. Only the SQL editor asks for it, as it reads all of them. */
const usageOf = (type: EventType | undefined) =>
  [
    'SELECT event, count()',
    'FROM events',
    'WHERE timestamp > now() - INTERVAL 1 DAY',
    ...(type === 'event_custom' ? ["AND event NOT LIKE '$%'"] : type === 'event_posthog' ? ["AND event LIKE '$%'"] : []),
    'GROUP BY event',
    'ORDER BY count() DESC',
  ].join('\n')

export function EventDefinitionsPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { q, only, status, tags = [], order } = search
  const change = (next: Partial<typeof search>) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const [text, setText] = useSearchText(q, (next) => change({ q: next }))
  useListMemory({
    key: 'event-definitions',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['q', 'only', 'status', 'tags', 'order'],
  })
  const [editing, setEditing] = useState<EventDefinition | null>(null)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [isTagging, setTagging] = useState(false)
  const openNew = () => change({ new: true })
  useShortcut('mod+alt+n', 'Create event', openNew)
  useShortcut('mod+alt+f', 'Search', () => document.getElementById(SEARCH)?.focus())

  const events = useEventDefinitions(teamId, { search: q ?? '', type: only ?? null, verified: isVerified(status), tags, ordering: order ?? null })
  const known = useQuery(definitionTagsQuery(teamId, 'event_definitions'))
  const done = (updated: number) => {
    toast.success(`${plural(updated, 'event')} updated`)
    setSelected(new Set())
    void refreshDefinitions(client, teamId, 'event_definitions')
  }
  const bulk = useMutation({
    mutationFn: (next: BulkChange) => changeDefinitions(teamId, 'event_definitions', [...selected], next),
    onSuccess: done,
    onError: (error) => toast.error('The events were not updated', error.message),
  })
  const isFiltered = q !== undefined || only !== undefined || status !== undefined || tags.length > 0
  const kind = only === 'event_custom' ? 'custom ' : only === 'event_posthog' ? 'default ' : ''

  const columns: Column<EventDefinition>[] = [
    { id: 'icon', header: 'Kind', hideHeader: true, width: '2rem', cell: (item) => <DefinitionIcon kind="event_definitions" item={item} /> },
    // The server sorts. `sortValue` only makes the title a button.
    { id: 'name', header: 'Name', cell: (item) => <DefinitionName kind="event_definitions" item={item} />, sortValue: (item) => item.name },
    { id: 'last_seen_at', header: 'Last seen', belowOnPhone: true, cell: (item) => <Seen value={item.last_seen_at} />, sortValue: (item) => item.last_seen_at },
    { id: 'tags', header: 'Tags', belowOnPhone: true, cell: (item) => item.tags.length > 0 && <TagList tags={item.tags} /> },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (item) => (
        <span className="inline-flex items-center justify-end gap-1">
          <IconButton size="sm" label={`Edit ${item.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(item)} />
          <LinkButton
            size="sm"
            icon={<CirclePlay size={14} aria-hidden />}
            to="/project/$teamId/replay"
            params={{ teamId }}
            search={{ events: [item.name] }}
            aria-label={`View recordings with ${item.name}`}
          >
            <span className="max-sm:hidden">View recordings</span>
          </LinkButton>
        </span>
      ),
    },
  ]
  return (
    <>
      <DefinitionTabs />
      <SceneHeader name="Event definitions" canEdit={false} icon={<AppWindow size={20} aria-hidden />} />
      <div className="mb-3">
        <Banner>
          Looking for {kind}event usage statistics?{' '}
          <Link to="/project/$teamId/sql" params={{ teamId }} search={{ q: usageOf(only) }} className={TEXT_LINK}>
            Query with SQL
          </Link>
        </Banner>
      </div>
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-60 flex-1">
          <Input id={SEARCH} type="search" aria-label="Search for events" placeholder="Search for events" value={text} onValueChange={setText} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span aria-hidden>Tags:</span>
          <TagSelect tags={known.data} value={tags} onChange={(next) => change({ tags: next.length > 0 ? next : undefined })} />
          <span aria-hidden>Type:</span>
          <Select inline aria-label="Type" options={TYPES} value={only ?? 'all'} onChange={(next) => change({ only: next === 'all' ? undefined : next })} />
          <span aria-hidden>Status:</span>
          <StatusSelect value={status} onChange={(next) => change({ status: next })} />
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={openNew}>
            Create event
          </Button>
        </div>
      </div>
      <BulkBar count={selected.size} onClear={() => setSelected(new Set())}>
        <Menu
          align="end"
          trigger={
            <Button size="sm" loading={bulk.isPending}>
              Bulk edit
              <ChevronDown size={14} aria-hidden />
            </Button>
          }
        >
          <MenuItem onSelect={() => setTagging(true)}>Update tags</MenuItem>
          <MenuSeparator />
          <MenuItem onSelect={() => bulk.mutate({ verified: true })}>Verify</MenuItem>
          <MenuItem onSelect={() => bulk.mutate({ verified: false })}>Unverify</MenuItem>
          <MenuSeparator />
          <MenuItem onSelect={() => bulk.mutate({ hidden: true })}>Hide</MenuItem>
          <MenuItem onSelect={() => bulk.mutate({ hidden: false })}>Unhide</MenuItem>
        </Menu>
      </BulkBar>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Events"
          columns={columns}
          rows={events.rows}
          rowKey={(item) => item.id}
          selectedKey={editing?.id ?? null}
          selection={{ selected, onChange: setSelected }}
          expand={(item) => <TopProperties event={item.name} />}
          sort={order && { column: order.replace(/^-/, ''), descending: order.startsWith('-') }}
          onSortChange={({ column, descending }) => change({ order: `${descending ? '-' : ''}${column}` as NonNullable<typeof order> })}
          error={events.error}
          onRetry={events.refetch}
          more={events.more}
          empty={
            isFiltered ? (
              <EmptyState title="No event definitions">Nothing fits this search and these filters.</EmptyState>
            ) : (
              <EmptyState icon={<Tags size={20} aria-hidden />} title="No event definitions">
                They are listed here after your app has sent them.
              </EmptyState>
            )
          }
        />
      </div>
      <DefinitionPanel kind="event_definitions" item={editing} onClose={() => setEditing(null)} />
      <CreateEventDialog open={search.new === true} onClose={() => change({ new: undefined })} />
      <BulkTagsDialog kind="event_definitions" ids={[...selected]} open={isTagging} onClose={() => setTagging(false)} onDone={done} />
    </>
  )
}
