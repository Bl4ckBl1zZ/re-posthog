import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, type LinkProps, linkOptions } from '@tanstack/react-router'
import { Pause, Play, Plus, Send, Trash2 } from 'lucide-react'
import type { ReactNode } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Author as Maker } from '@/components/author'
import { Button, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { History } from '@/features/discussion'
import { useListMemory } from '@/lib/list-memory'
import { useSearchText } from '@/lib/search-text'
import { useShortcut } from '@/lib/shortcuts'

import {
  type Author,
  type BatchExport,
  deleteDestination,
  deleteExport,
  type Destination,
  destinationKeys,
  destinationsQuery,
  exportKeys,
  exportsQuery,
  restoreDestination,
  restoreExport,
  templatesQuery,
  updateDestination,
  updateExport,
} from './api'
import { isOnlyIssues } from './filters'
import { KindIcon } from './gallery'
import { authorName, LastWeek, StateBadge } from './parts'
import type { ListSearch } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/destinations')

export function DestinationsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const { tab = 'events' } = search
  const navigate = route.useNavigate()
  useListMemory<ListSearch>({ key: 'destinations', search, navigate: (kept) => void navigate({ search: kept, replace: true }), keep: ['tab', 'search', 'by', 'paused'] })
  const isExports = tab === 'exports'
  const create = () =>
    void (isExports
      ? navigate({ to: '/project/$teamId/batch_exports/new', params: { teamId } })
      : navigate({ to: '/project/$teamId/destinations/new', params: { teamId }, search: {} }))
  useShortcut('n', isExports ? 'New export' : 'New destination', create, { group: 'Destinations' })
  return (
    <>
      <SceneHeader
        name="Destinations"
        icon={<Send size={18} aria-hidden />}
        description="Send events to other services as they come in, or as files to your own storage."
        actions={
          <LinkButton
            size="sm"
            variant="primary"
            icon={<Plus size={14} aria-hidden />}
            to={isExports ? '/project/$teamId/batch_exports/new' : '/project/$teamId/destinations/new'}
            params={{ teamId }}
          >
            {isExports ? 'New export' : 'New destination'}
          </LinkButton>
        }
      />
      <Tabs
        label="Kind of destination"
        value={tab}
        onChange={(next) => void navigate({ search: { ...search, tab: next === 'events' ? undefined : next } })}
        tabs={[
          { value: 'events', label: 'Real-time', content: <DestinationList /> },
          { value: 'exports', label: 'Batch exports', content: <ExportList /> },
          { value: 'notifications', label: 'Notifications', content: <DestinationList notifications /> },
          {
            value: 'history',
            label: 'History',
            content: (
              <div className="flex flex-col gap-6">
                <section aria-label="History of destinations">
                  <h2 className="mb-2 text-base font-semibold">Destinations</h2>
                  <History scope="HogFunction" />
                </section>
                <section aria-label="History of batch exports">
                  <h2 className="mb-2 text-base font-semibold">Batch exports</h2>
                  <History scope="BatchExport" />
                </section>
              </div>
            ),
          },
        ]}
      />
    </>
  )
}

interface Item {
  id: string
  name: string
  description?: string
  enabled: boolean
  created_by: Author | null
}

interface ListProps<Row extends Item> {
  label: string
  rows: Row[] | undefined
  error: Error | null
  onRetry: () => void
  columns: Column<Row>[]
  /** More words to find it by. */
  words: (row: Row) => string
  linkTo: (row: Row) => Pick<LinkProps, 'to' | 'params' | 'search'>
  empty: ReactNode
  toggle: (row: Row) => void
  remove: (row: Row) => void
}

/** The search, who has made it, and those that are off: the same for all lists. */
function List<Row extends Item>({ label, rows: all, error, onRetry, columns, words, linkTo, empty, toggle, remove }: ListProps<Row>) {
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const change = (next: ListSearch) => void navigate({ search: { ...search, ...next }, replace: true })
  const [text, setText] = useSearchText(search.search, (next) => change({ search: next }))
  const wanted = (search.search ?? '').trim().toLowerCase()
  const authors = new Map(all?.flatMap(({ created_by }) => (created_by ? [[created_by.id, authorName(created_by)] as const] : [])))
  const found = all?.filter((row) => `${row.name} ${row.description ?? ''} ${words(row)}`.toLowerCase().includes(wanted) && (search.by === undefined || row.created_by?.id === search.by))
  const rows = found?.filter(({ enabled }) => enabled || search.paused !== false)
  const hidden = (all?.length ?? 0) - (rows?.length ?? 0)
  const showAll = () => change({ search: undefined, by: undefined, paused: undefined })
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-3">
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search" placeholder="Search..." value={text} onValueChange={setText} />
        </div>
        <span className="flex-1" />
        <span className="flex items-center gap-2">
          <span className="text-muted">Created by:</span>
          <Select
            inline
            aria-label="Created by"
            value={String(search.by ?? 'any')}
            options={[{ value: 'any', label: 'Any user' }, ...[...authors].map(([id, name]) => ({ value: String(id), label: name }))]}
            onChange={(value) => change({ by: value === 'any' ? undefined : Number(value) })}
          />
        </span>
        <Checkbox label="Show paused" checked={search.paused !== false} onChange={(on) => change({ paused: on ? undefined : false })} />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable<Row>
          label={label}
          rows={rows}
          rowKey={(row) => row.id}
          error={error}
          onRetry={onRetry}
          defaultSort={{ column: 'name', descending: false }}
          rowLink={linkTo}
          rowMenu={(row) => [
            row.enabled
              ? { label: 'Pause', icon: <Pause size={14} aria-hidden />, onSelect: () => toggle(row) }
              : { label: 'Unpause', icon: <Play size={14} aria-hidden />, onSelect: () => toggle(row) },
            { label: 'Delete', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => remove(row) },
          ]}
          empty={all?.length === 0 ? empty : <EmptyState title="Nothing matches these filters" action={<Button onClick={showAll}>Clear filters</Button>} />}
          columns={columns}
        />
        {hidden > 0 && rows && rows.length > 0 && (
          <p className="border-t border-line px-4 py-2 text-muted">
            {hidden} hidden.{' '}
            <button type="button" onClick={showAll} className="rounded-sm font-medium text-accent hover:underline">
              Show all
            </button>
          </p>
        )}
      </div>
    </div>
  )
}

function NameCell({ kind, name, description }: { kind: string; name: string; description: string }) {
  return (
    <span className="flex items-center gap-3 py-0.5">
      <KindIcon kind={kind} />
      <span className="min-w-0">
        <span className="block font-semibold wrap-anywhere">{name}</span>
        <span className="line-clamp-2 block font-normal text-muted wrap-anywhere">{description}</span>
      </span>
    </span>
  )
}

function useActions<Row extends Item>(what: string, keys: readonly unknown[], { update, remove, restore }: { update: (id: string, enabled: boolean) => Promise<unknown>; remove: (id: string) => Promise<unknown>; restore: (id: string) => Promise<unknown> }) {
  const client = useQueryClient()
  const refresh = () => client.invalidateQueries({ queryKey: keys })
  const onError = (error: Error) => toast.error('This did not work', error.message)
  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => update(id, enabled),
    onSuccess: async (_, { enabled }) => {
      await refresh()
      toast.success(`${what} ${enabled ? 'started' : 'paused'}`)
    },
    onError,
  })
  const drop = useMutation({
    mutationFn: ({ id }: { id: string; name: string }) => remove(id),
    onSuccess: async (_, { id, name }) => {
      toast.undo(`${name} deleted`, () => restore(id).finally(refresh))
      await refresh()
    },
    onError,
  })
  return {
    toggle: ({ id, enabled }: Row) => toggle.mutate({ id, enabled: !enabled }),
    remove: ({ id, name }: Row) => drop.mutate({ id, name }),
  }
}

function DestinationList({ notifications = false }: { notifications?: boolean }) {
  const teamId = useTeamId()
  const list = useQuery(destinationsQuery(teamId))
  const templates = useQuery(templatesQuery(teamId))
  const actions = useActions<Destination>('Destination', destinationKeys(teamId), {
    update: (id, enabled) => updateDestination(teamId, id, { enabled }),
    remove: (id) => deleteDestination(teamId, id),
    restore: (id) => restoreDestination(teamId, id),
  })
  const kind = (id: string) => templates.data?.find((template) => template.id === id)?.name ?? id
  return (
    <>
      {notifications && <p className="mb-3 text-muted">Destinations that tell about new errors, errors that are back, and many more errors than usual.</p>}
      <List<Destination>
        {...actions}
        label={notifications ? 'Notifications' : 'Destinations'}
        rows={list.data?.filter(({ filters }) => isOnlyIssues(filters) === notifications)}
        error={list.error}
        onRetry={() => void list.refetch()}
        words={(row) => kind(row.template_id)}
        linkTo={(row) => linkOptions({ to: '/project/$teamId/destinations/$destinationId', params: { teamId, destinationId: row.id } })}
        empty={
          notifications ? (
            <EmptyState icon={<Send size={20} aria-hidden />} title="No notifications yet">
              Make a destination, and tick “New error” under “From error tracking”.
            </EmptyState>
          ) : (
            <EmptyState icon={<Send size={20} aria-hidden />} title="No destinations yet">
              Send events to a webhook, Slack, Discord, Teams, e-mail and more.
            </EmptyState>
          )
        }
        columns={[
          { id: 'name', header: 'Name', cell: (row) => <NameCell kind={row.template_id} name={row.name} description={row.description || kind(row.template_id)} />, sortValue: (row) => row.name },
          { id: 'by', header: 'Created by', cell: (row) => <Maker of={row.created_by} />, sortValue: (row) => authorName(row.created_by), belowOnPhone: true },
          { id: 'updated', header: 'Last updated', cell: (row) => <TimeAgo value={row.updated_at} />, sortValue: (row) => row.updated_at, belowOnPhone: true },
          {
            id: 'week',
            header: 'Last 7 days',
            cell: (row) => <LastWeek days={row.last_week} link={{ destinationId: row.id }} unit="events" />,
            sortValue: (row) => row.last_week?.reduce((sum, day) => sum + day.sent + day.failed, 0) ?? 0,
            belowOnPhone: true,
          },
          { id: 'state', header: 'Status', cell: (row) => <StateBadge {...row} />, sortValue: (row) => Number(row.enabled) },
        ]}
      />
    </>
  )
}

const EVERY = { hour: 'Hourly', day: 'Daily', week: 'Weekly' }

function ExportList() {
  const teamId = useTeamId()
  const list = useQuery(exportsQuery(teamId))
  const actions = useActions<BatchExport>('Export', exportKeys(teamId), {
    update: (id, enabled) => updateExport(teamId, id, { enabled }),
    remove: (id) => deleteExport(teamId, id),
    restore: (id) => restoreExport(teamId, id),
  })
  return (
    <List<BatchExport>
      {...actions}
      label="Batch exports"
      rows={list.data}
      error={list.error}
      onRetry={() => void list.refetch()}
      words={(row) => row.bucket}
      linkTo={(row) => linkOptions({ to: '/project/$teamId/batch_exports/$exportId', params: { teamId, exportId: row.id } })}
      empty={
        <EmptyState icon={<Send size={20} aria-hidden />} title="No exports yet">
          Write all events of each hour, day or week to a file in S3, as Parquet or JSON lines.
        </EmptyState>
      }
      columns={[
        { id: 'name', header: 'Name', cell: (row) => <NameCell kind="s3" name={row.name} description={`S3: ${row.bucket}`} />, sortValue: (row) => row.name },
        { id: 'interval', header: 'Interval', cell: (row) => EVERY[row.interval], sortValue: (row) => ['hour', 'day', 'week'].indexOf(row.interval), belowOnPhone: true },
        { id: 'by', header: 'Created by', cell: (row) => <Maker of={row.created_by} />, sortValue: (row) => authorName(row.created_by), belowOnPhone: true },
        { id: 'created', header: 'Created', cell: (row) => <TimeAgo value={row.created_at} />, sortValue: (row) => row.created_at, belowOnPhone: true },
        { id: 'week', header: 'Last 7 days', cell: (row) => <LastWeek days={row.last_week} link={{ exportId: row.id }} unit="files" />, belowOnPhone: true },
        { id: 'state', header: 'Status', cell: (row) => <StateBadge {...row} />, sortValue: (row) => Number(row.enabled) },
      ]}
    />
  )
}
