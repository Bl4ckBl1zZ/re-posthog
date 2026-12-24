import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate, useSearch } from '@tanstack/react-router'
import { ChartLine, ChevronLeft, ChevronRight, Copy, Eye, Heart, Pencil, TextCursorInput, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { useProjectTags } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { History } from '@/features/discussion'
import { membersQuery } from '@/features/settings/api'
import { formatNumber } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { createInsight, type Insight, type InsightChanges, insightsQuery, PAGE_SIZE, updateInsight } from './api'
import { BulkActions } from './bulk-actions'
import { DraftRow } from './draft-row'
import { ICONS } from './kinds'
import { NameDialog } from './name-dialog'
import { NewInsightButton } from './new-insight-menu'
import { Notifications } from './notifications'
import { PickMany } from './pick-many'
import { describeQuery, type InsightType, KINDS, typeLabel, typeOf } from './query'
import type { ListSearch } from './routes'

const TYPES = [
  { value: 'all', label: 'All types' },
  ...KINDS.map(({ type, label }) => ({ value: type, label })),
  { value: 'SQL', label: 'SQL' },
  { value: 'JSON', label: 'Other' },
]

type TabName = 'all' | 'alerts' | NonNullable<ListSearch['tab']>
const TABS: { value: TabName; label: string }[] = [
  { value: 'all', label: 'All insights' },
  { value: 'yours', label: 'My insights' },
  { value: 'alerts', label: 'Alerts' },
  { value: 'notifications', label: 'Notifications' },
  { value: 'history', label: 'History' },
]

/** Columns of the table and what the server calls them. */
const ORDER: Record<string, string> = { name: 'name', creator: 'created_by', created: 'created_at', changed: 'last_modified_at', viewed: 'last_viewed_at' }

const nameOf = ({ name, query }: Pick<Insight, 'name' | 'query'>) => name || describeQuery(query)

export function InsightsPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const { tab = 'all' } = useSearch({ from: '/signed-in/project/$teamId/insights' })
  useShortcut('s then q', 'SQL editor', () => void navigate({ to: '/project/$teamId/sql', params: { teamId } }), { group: 'Insights' })
  const go = (next: TabName) => {
    if (next === 'alerts') void navigate({ to: '/project/$teamId/alerts', params: { teamId } })
    else void navigate({ to: '/project/$teamId/insights', params: { teamId }, search: next === 'all' ? {} : { tab: next } })
  }
  const content = tab === 'notifications' ? <Notifications /> : tab === 'history' ? <History scope="Insight" /> : <List key={tab} isMine={tab === 'yours'} />
  return (
    <>
      <PageHeader title="Insights" description="Charts and tables about what people do in your product." actions={<NewInsightButton />} />
      <Tabs<TabName> label="Insights" value={tab} onChange={go} tabs={TABS.map((one) => ({ ...one, content: one.value === tab && content }))} />
    </>
  )
}

function List({ isMine }: { isMine: boolean }) {
  const teamId = useTeamId()
  const { organization } = useCurrentProject()
  const client = useQueryClient()
  const navigate = useNavigate()
  const search = useSearch({ from: '/signed-in/project/$teamId/insights' })
  /** Other filters start again at the first page. */
  const set = (next: ListSearch) => void navigate({ to: '.', search: (before) => ({ ...before, page: undefined, ...next }), replace: true })
  useListMemory<ListSearch>({
    key: 'insights',
    search,
    navigate: (next) => void navigate({ to: '.', search: next, replace: true }),
    keep: ['search', 'type', 'favorited', 'tags', 'created_by', 'order'],
  })
  const [text, setText] = useState(search.search ?? '')
  // From the memory of the list, or Back.
  const [from, setFrom] = useState(search.search)
  if (search.search !== from) {
    setFrom(search.search)
    if ((search.search ?? '') !== text.trim()) setText(search.search ?? '')
  }
  const settled = useSettled(text.trim())
  useEffect(() => {
    // Only what somebody typed changes the address, not what came from it.
    if (settled !== (from ?? '').trim()) void navigate({ to: '.', search: (before) => ({ ...before, search: settled || undefined, page: undefined }), replace: true })
    // eslint-disable-next-line react-hooks/exhaustive-deps -- see above
  }, [settled])

  const page = Math.max(1, Math.floor(search.page ?? 1))
  const list = useQuery(insightsQuery(teamId, { ...search, mine: isMine }, page))
  const rows = list.data?.results
  const tags = useProjectTags(teamId)
  const members = useQuery({ ...membersQuery(organization.id), enabled: !isMine })

  // What is ticked belongs to the rows in sight.
  const shown = JSON.stringify([search, isMine])
  const [ticked, setTicked] = useState<{ of: string; keys: Set<string> }>({ of: shown, keys: new Set() })
  const selected = ticked.of === shown ? ticked.keys : new Set<string>()
  const chosen = (rows ?? []).filter(({ id }) => selected.has(String(id)))

  const [renaming, setRenaming] = useState<Insight | null>(null)
  const [deleting, setDeleting] = useState<Insight | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: ['insights', teamId] })
  const change = useMutation({
    mutationFn: ({ insight, changes }: { insight: Insight; changes: InsightChanges }) => updateInsight(teamId, insight.short_id, changes),
    onSuccess: async (_, { insight, changes }) => {
      if (changes.name !== undefined) {
        setRenaming(null)
        toast.success('Insight renamed')
      }
      if (changes.deleted) {
        setDeleting(null)
        toast.undo(`${nameOf(insight)} has been deleted`, async () => {
          await updateInsight(teamId, insight.short_id, { deleted: false })
          await refresh()
        })
      }
      if (changes.name !== undefined || changes.deleted) void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
      await refresh()
    },
    onError: (error, { changes }) => {
      if (changes.favorited !== undefined) toast.error('Could not save', error.message)
    },
  })
  const duplicate = useMutation({
    mutationFn: ({ id, name, description, tags: own, query }: Insight) => {
      if (!query) throw new Error('It has no query.')
      return createInsight(teamId, { name: name && `${name} (copy)`, description, tags: own, query, copy_of: id })
    },
    onSuccess: async () => {
      toast.success('Insight duplicated')
      await refresh()
    },
    onError: (error) => toast.error('Could not copy the insight', error.message),
  })

  const order = search.order ?? '-last_modified_at'
  const column = Object.keys(ORDER).find((id) => ORDER[id] === order.replace(/^-/, ''))
  const sort: Sort | undefined = column === undefined ? undefined : { column, descending: order.startsWith('-') }
  const isFiltered = Boolean(settled || search.type || search.favorited || search.created_by || search.tags)
  const link = (insight: Insight, isEdit = false) => ({
    to: isEdit ? ('/project/$teamId/insights/$shortId/edit' as const) : ('/project/$teamId/insights/$shortId' as const),
    params: { teamId, shortId: insight.short_id },
  })

  const columns: Column<Insight>[] = [
    {
      id: 'name',
      header: 'Name',
      sortValue: nameOf,
      cell: (row) => {
        const type = typeOf(row.query)
        const Icon = ICONS[type]
        return (
          <span className="flex min-w-0 items-center gap-3">
            <span title={typeLabel(type)} className="shrink-0 text-muted">
              <Icon size={18} aria-hidden />
            </span>
            <span className="flex min-w-0 flex-col">
              <span className="font-medium wrap-anywhere">{row.name || <i>{describeQuery(row.query)}</i>}</span>
              {row.description && <span className="line-clamp-1 text-xs text-muted">{row.description}</span>}
            </span>
          </span>
        )
      },
    },
    {
      id: 'favourite',
      header: 'Favourite',
      hideHeader: true,
      width: '2.5rem',
      cell: (row) => (
        <IconButton
          size="sm"
          label={`${row.favorited ? 'Remove from' : 'Add to'} favourites: ${nameOf(row)}`}
          aria-pressed={row.favorited}
          icon={<Heart size={14} aria-hidden fill={row.favorited ? 'currentColor' : 'none'} className={row.favorited ? 'text-danger' : undefined} />}
          onClick={() => change.mutate({ insight: row, changes: { favorited: !row.favorited } })}
        />
      ),
    },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: ({ tags: own }) =>
        own.length > 0 && (
          <span className="flex flex-wrap gap-1">
            {own.toSorted((a, b) => a.localeCompare(b)).map((tag) => (
              <button key={tag} type="button" aria-label={`Only with the tag ${tag}`} onClick={() => set({ tags: [tag] })} className="relative rounded-sm">
                <Badge>{tag}</Badge>
              </button>
            ))}
          </span>
        ),
    },
    {
      id: 'creator',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by }) => created_by?.first_name,
      cell: ({ created_by }) => (created_by ? created_by.first_name || created_by.email : ''),
    },
    { id: 'created', header: 'Created', align: 'right', belowOnPhone: true, sortValue: ({ created_at }) => created_at, cell: ({ created_at }) => <TimeAgo value={created_at} /> },
    { id: 'changed', header: 'Last modified', belowOnPhone: true, sortValue: ({ last_modified_at }) => last_modified_at, cell: ({ last_modified_at }) => <TimeAgo value={last_modified_at} /> },
    { id: 'viewed', header: 'Last viewed', belowOnPhone: true, sortValue: ({ last_viewed_at }) => last_viewed_at, cell: ({ last_viewed_at }) => <TimeAgo value={last_viewed_at} empty="Never" /> },
  ]
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2 pb-3">
        <div className="w-full sm:w-64">
          <Input type="search" autoFocus aria-label="Search for insights" placeholder="Search for insights" value={text} onValueChange={setText} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Select inline aria-label="Type of insight" options={TYPES} value={search.type ?? 'all'} onChange={(type) => set({ type: type === 'all' ? undefined : (type as InsightType) })} />
          <PickMany
            label="Tags"
            options={tags.data?.map((tag) => ({ value: tag, label: tag }))}
            values={search.tags ?? []}
            onChange={(next) => set({ tags: next.length > 0 ? next : undefined })}
          />
          {!isMine && (
            <PickMany
              label="Created by"
              options={members.data?.map(({ user_id, user: { name, email } }) => ({ value: String(user_id), label: name || email }))}
              values={(search.created_by ?? []).map(String)}
              onChange={(next) => set({ created_by: next.length > 0 ? next.map(Number) : undefined })}
            />
          )}
          <Button
            aria-pressed={search.favorited ?? false}
            icon={<Heart size={14} aria-hidden fill={search.favorited ? 'currentColor' : 'none'} className={search.favorited ? 'text-danger' : undefined} />}
            onClick={() => set({ favorited: search.favorited ? undefined : true })}
          >
            Favourites
          </Button>
        </div>
      </div>
      <BulkActions insights={chosen} onClear={() => setTicked({ of: shown, keys: new Set() })} />
      <Panel flush>
        <DraftRow />
        <DataTable
          label="Insights"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          rowLink={(row) => link(row)}
          error={list.error}
          onRetry={() => void list.refetch()}
          sort={sort}
          onSortChange={(next) => set({ order: `${next.descending ? '-' : ''}${ORDER[next.column] ?? 'last_modified_at'}` })}
          selection={{ selected, onChange: (keys) => setTicked({ of: shown, keys }) }}
          rowMenu={(row) => [
            { label: 'View', icon: <Eye size={14} aria-hidden />, link: link(row) },
            { label: 'Edit', icon: <Pencil size={14} aria-hidden />, link: link(row, true), separator: true },
            {
              label: 'Rename',
              icon: <TextCursorInput size={14} aria-hidden />,
              onSelect: () => {
                change.reset()
                setRenaming(row)
              },
            },
            { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => duplicate.mutate(row) },
            {
              label: 'Delete insight',
              icon: <Trash2 size={14} aria-hidden />,
              danger: true,
              separator: true,
              onSelect: () => {
                change.reset()
                setDeleting(row)
              },
            },
          ]}
          empty={
            isFiltered ? (
              <EmptyState title="No insight fits">Try other words or fewer filters.</EmptyState>
            ) : (
              <EmptyState icon={<ChartLine size={20} aria-hidden />} title={isMine ? 'You have made no insights yet' : 'No insights yet'}>
                Make a chart of what people do in your product, and save it here.
              </EmptyState>
            )
          }
        />
        {list.data && <PageLine page={page} count={list.data.count} onPage={(next) => void navigate({ to: '.', search: (before) => ({ ...before, page: next === 1 ? undefined : next }) })} />}
      </Panel>
      {renaming && (
        <NameDialog
          title="Rename insight"
          submit="Rename"
          name={nameOf(renaming)}
          isSaving={change.isPending}
          error={change.error}
          onSave={(name) => change.mutate({ insight: renaming, changes: { name } })}
          onClose={() => setRenaming(null)}
        />
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title="Delete insight?"
        confirmLabel="Delete"
        onConfirm={() => deleting && change.mutate({ insight: deleting, changes: { deleted: true } })}
        pending={change.isPending}
        error={change.error}
      >
        “{deleting ? nameOf(deleting) : ''}” also disappears from the dashboards that show it, and its alerts and subscriptions stop.
      </ConfirmDialog>
    </>
  )
}

/** Which rows are shown of how many, and the way to the others. */
function PageLine({ page, count, onPage }: { page: number; count: number; onPage: (page: number) => void }) {
  if (count === 0) return null
  const last = Math.max(1, Math.ceil(count / PAGE_SIZE))
  const from = (page - 1) * PAGE_SIZE + 1
  const to = Math.min(count, page * PAGE_SIZE)
  return (
    <nav aria-label="Pages" className="flex items-center justify-end gap-2 border-t border-line px-3 py-2 text-muted">
      <span className="tabular-nums">
        {from > count ? 'No insights here' : `${formatNumber(from)}–${formatNumber(to)}`} of {formatNumber(count)} {count === 1 ? 'insight' : 'insights'}
      </span>
      <IconButton size="sm" label="Previous page" disabled={page <= 1} icon={<ChevronLeft size={14} aria-hidden />} onClick={() => onPage(Math.min(last, page - 1))} />
      <IconButton size="sm" label="Next page" disabled={page >= last} icon={<ChevronRight size={14} aria-hidden />} onClick={() => onPage(page + 1)} />
    </nav>
  )
}
