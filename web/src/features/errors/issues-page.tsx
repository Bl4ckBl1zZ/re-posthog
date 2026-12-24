import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Bug, ExternalLink, EyeOff, GitMerge, RefreshCw, X } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { BulkBar } from '@/components/bulk-bar'
import { Button, IconButton, LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { Menu, MenuChoice, MenuSeparator } from '@/components/menu'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { quickProperties, readChoices, writeChoices } from '@/features/dashboards/quick-filters'
import { formatCompact, formatDateTime, formatNumber, plural } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import {
  changeIssues,
  type IssueChange,
  issuesQuery,
  type ListedIssue,
  mergeIssues,
  type Order,
  ORDERS,
  refreshIssues,
  SEVERITIES,
  type Status,
  STATUSES,
  tagsQuery,
} from './api'
import {
  AssigneeMenu,
  type Bucket,
  ErrorPages,
  RuntimeIcon,
  SEVERITY_LABELS,
  SeverityMenu,
  STATUS_LABELS,
  StatusMenu,
  useAssignees,
  VolumeBars,
} from './parts'
import { QuickFilters, quickFiltersQuery } from './quick-filters'
import type { ListSearch } from './routes'
import { rangeOf, ScopeFilters, scopeOf } from './scope-bar'
import { useWayBack } from './way-back'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking')

/** Under it, the browser keeps what the list showed last, for the way back from an issue. */
export const WAY_BACK = 'errors-last'
/** As in PostHog, these also stay for the next visit. */
const KEPT: (keyof ListSearch)[] = ['status', 'severity', 'tag', 'assignee', 'order', 'ascending']

const STATUS_OPTIONS = [
  ...STATUSES.map((value) => ({ value, label: STATUS_LABELS[value] })),
  { value: 'all' as const, label: 'Every status' },
]
const SEVERITY_OPTIONS = [
  { value: '' as const, label: 'Any severity' },
  ...SEVERITIES.map((value) => ({ value, label: SEVERITY_LABELS[value] })),
]
const ORDER_LABELS: Record<Order, string> = {
  last_seen: 'Last seen',
  first_seen: 'First seen',
  occurrences: 'Occurrences',
  users: 'Users',
  sessions: 'Sessions',
  severity: 'Severity',
}
const DEFAULT_STATUS: Status = 'active'

export function IssuesPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { options } = useAssignees()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim(), 400)
  const [picked, setPicked] = useState<Set<string>>(() => new Set())
  const tags = useQuery(tagsQuery(team.id)).data ?? []
  const quick = useQuery(quickFiltersQuery(team.id)).data ?? []
  const choices = readChoices(search.quick)
  const change = (next: ListSearch) => {
    setPicked(new Set())
    void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  }
  useListMemory({
    key: 'errors',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: KEPT,
  })
  useWayBack(WAY_BACK, search)

  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, search: settled || undefined }), replace: true })
  }, [navigate, settled])

  const status = search.status ?? DEFAULT_STATUS
  const order = search.order ?? 'last_seen'
  const ascending = search.ascending ?? false
  const hidden = (search.hide ?? '').split(',').filter((id) => id !== '')
  const list = useInfiniteQuery(
    issuesQuery(team.id, {
      ...scopeOf(search, quickProperties(quick, choices)),
      status: status === 'all' ? null : status,
      severity: search.severity ?? null,
      tag: search.tag ?? null,
      assignee: search.assignee === undefined ? null : Number(search.assignee),
      search: search.search ?? '',
      ...(hidden.length > 0 && { exclude: hidden }),
      order_by: order,
      ascending,
    }),
  )
  const reload = () => void list.refetch()
  useShortcut('r', 'Reload issues', reload, { group: 'Error tracking' })
  const rows = list.data?.pages.flatMap(({ results }) => results)
  const chosen = rows?.filter(({ id }) => picked.has(id)) ?? []
  const scope = { date_from: search.date_from, date_to: search.date_to, filters: search.filters, any: search.any, external: search.external }

  const count = (id: 'sessions' | 'occurrences' | 'users', header: string, none?: string): Column<ListedIssue> => ({
    id,
    header,
    align: 'right',
    belowOnPhone: id !== 'occurrences',
    cell: ({ aggregations }) => {
      const value = aggregations[id]
      return value === 0 && none !== undefined ? (
        <Tooltip content={none}>
          <span tabIndex={0} className="rounded-sm text-lg text-muted">
            –
          </span>
        </Tooltip>
      ) : (
        <span title={formatNumber(value)} className="text-lg font-medium tabular-nums">
          {formatCompact(value)}
        </span>
      )
    },
  })
  const columns: Column<ListedIssue>[] = [
    { id: 'issue', header: 'Issue', width: '50%', cell: (issue) => <IssueCell issue={issue} scope={scope} /> },
    count('occurrences', 'Occurrences'),
    count('sessions', 'Sessions', 'These exceptions came without a session ID.'),
    count('users', 'Users'),
    {
      id: 'volume',
      header: 'Volume',
      belowOnPhone: true,
      width: '15rem',
      cell: (issue) => <Volume issue={issue} timezone={team.timezone} withFirst={order === 'first_seen'} />,
    },
  ]
  const isFiltered = [search.search, search.filters, search.assignee, search.severity, search.tag, search.quick, search.hide].some(
    (one) => one !== undefined,
  )

  return (
    <>
      <SceneHeader
        name="Error tracking"
        description="Exceptions from your apps, grouped into issues."
        actions={
          <LinkButton to="/project/$teamId/settings/install" params={{ teamId: team.id }}>
            How to send events
          </LinkButton>
        }
      />
      <ErrorPages />
      <div role="group" aria-label="Filters" className="sticky top-0 z-10 -mx-1 mb-3 flex flex-col gap-2 bg-page px-1 py-2 max-md:static">
        <div className="flex flex-wrap items-center gap-2">
          <ReloadButton isLoading={list.isFetching} onReload={reload} label="Reload issues" />
          <DateRangePicker
            value={rangeOf(search)}
            onChange={({ date_from, date_to }) => change({ date_from: date_from ?? undefined, date_to: date_to ?? undefined })}
          />
          <Select
            inline
            aria-label="Status"
            options={STATUS_OPTIONS}
            value={status}
            onChange={(next) => change({ status: next === DEFAULT_STATUS ? undefined : next })}
          />
          <Select
            inline
            aria-label="Severity"
            options={SEVERITY_OPTIONS}
            value={search.severity ?? ''}
            onChange={(severity) => change({ severity: severity || undefined })}
          />
          {(tags.length > 0 || search.tag !== undefined) && (
            <Select
              inline
              aria-label="Tag"
              options={[
                { value: '', label: 'Any tag' },
                ...[...new Set([...tags, ...(search.tag === undefined ? [] : [search.tag])])].map((tag) => ({ value: tag, label: tag })),
              ]}
              value={search.tag ?? ''}
              onChange={(tag) => change({ tag: tag || undefined })}
            />
          )}
          <Select
            inline
            aria-label="Assignee"
            options={[{ value: '', label: 'Any assignee' }, ...options]}
            value={search.assignee ?? ''}
            onChange={(assignee) => change({ assignee: assignee || undefined })}
          />
          <Switch
            label="Leave out internal and test users"
            checked={search.external ?? false}
            onChange={(external) => change({ external: external || undefined })}
          />
          <QuickFilters filters={quick} choices={choices} onChange={(next) => change({ quick: writeChoices(next) })} />
        </div>
        <div className="flex flex-wrap items-start gap-2">
          <div className="w-full sm:w-64">
            <Input type="search" aria-label="Search issues" placeholder="Search" value={text} onValueChange={setText} />
          </div>
          <div className="min-w-0 flex-1">
            <ScopeFilters search={search} onChange={change} />
          </div>
          <SortMenu order={order} ascending={ascending} onChange={change} />
        </div>
        {hidden.length > 0 && (
          <p className="flex items-center gap-2 text-xs text-muted">
            {plural(hidden.length, 'issue')} hidden from this list
            <Button size="sm" variant="ghost" icon={<X size={12} aria-hidden />} onClick={() => change({ hide: undefined })}>
              Show again
            </Button>
          </p>
        )}
      </div>
      {chosen.length > 0 && (
        <SelectionBar
          issues={chosen}
          scope={scope}
          onDone={() => setPicked(new Set())}
          onHide={(ids) => change({ hide: [...hidden, ...ids].join(',') })}
        />
      )}
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Issues"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          selection={{ selected: picked, onChange: setPicked }}
          error={list.isFetchNextPageError ? null : list.error}
          onRetry={reload}
          more={{
            hasMore: list.hasNextPage,
            isLoading: list.isFetchingNextPage,
            error: list.isFetchNextPageError ? list.error : null,
            load: () => void list.fetchNextPage(),
          }}
          empty={
            <EmptyState icon={<Bug size={20} aria-hidden />} title="No issues found">
              {isFiltered || status !== 'all' ? (
                'Try a longer time, other filters, or take away the assignee.'
              ) : (
                <>
                  Turn on exception capture in your SDK, or call <code>captureException</code>.
                </>
              )}
            </EmptyState>
          }
        />
      </div>
    </>
  )
}

export function ReloadButton({ isLoading, onReload, label }: { isLoading: boolean; onReload: () => void; label: string }) {
  return <IconButton label={label} variant="secondary" loading={isLoading} icon={<RefreshCw size={14} aria-hidden />} onClick={onReload} />
}

function SortMenu({ order, ascending, onChange }: { order: Order; ascending: boolean; onChange: (search: ListSearch) => void }) {
  const Icon = ascending ? ArrowUpNarrowWide : ArrowDownWideNarrow
  return (
    <Menu
      align="end"
      trigger={<Button icon={<Icon size={14} aria-hidden />} aria-label={`Sort: ${ORDER_LABELS[order]}, ${ascending ? 'ascending' : 'descending'}`}>{ORDER_LABELS[order]}</Button>}
    >
      <MenuChoice
        label="Sort by"
        value={order}
        options={ORDERS.map((value) => ({ value, label: ORDER_LABELS[value] }))}
        onChange={(next) => {
          const found = ORDERS.find((one) => one === next)
          onChange({ order: found === 'last_seen' ? undefined : found })
        }}
      />
      <MenuSeparator />
      <MenuChoice
        label="Direction"
        value={ascending ? 'ascending' : 'descending'}
        options={[
          { value: 'descending', label: 'Descending' },
          { value: 'ascending', label: 'Ascending' },
        ]}
        onChange={(next) => onChange({ ascending: next === 'ascending' || undefined })}
      />
    </Menu>
  )
}

function useChange(ids: readonly string[], onDone?: () => void) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  return useMutation({
    mutationFn: (next: IssueChange) => changeIssues(team.id, ids, next),
    onSuccess: async () => {
      await refreshIssues(client, team.id)
      if (ids.length > 1) toast.success(`${plural(ids.length, 'issue')} changed`)
      onDone?.()
    },
    onError: (error) => toast.error(ids.length === 1 ? 'Could not change the issue' : 'Could not change the issues', error.message),
  })
}

type LinkScope = Pick<ListSearch, 'date_from' | 'date_to' | 'filters' | 'any' | 'external'>

/** Name, message and place of an issue, and what can be changed without opening it. */
function IssueCell({ issue, scope }: { issue: ListedIssue; scope: LinkScope }) {
  const { team } = useCurrentProject()
  const change = useChange([issue.id])
  return (
    <div className="flex min-w-0 flex-col gap-0.5 py-1 sm:min-w-72">
      <div className="flex min-w-0 items-center gap-1.5">
        <RuntimeIcon library={issue.library} />
        <Link
          to="/project/$teamId/error_tracking/$issueId"
          params={{ teamId: team.id, issueId: issue.id }}
          search={scope}
          className="min-w-0 truncate rounded-sm font-semibold hover:text-accent hover:underline"
        >
          {issue.name || 'Unknown error'}
        </Link>
      </div>
      <p title={issue.description} className="truncate text-muted">
        {issue.description}
      </p>
      {(issue.function || issue.source) && (
        <p className="truncate font-mono text-xs text-muted italic">{[issue.function, issue.source].filter(Boolean).join(' in ')}</p>
      )}
      <div className="mt-1 flex flex-wrap items-center gap-1">
        <StatusMenu value={issue.status} disabled={change.isPending} onChange={(status) => change.mutate({ status })} />
        <SeverityMenu value={issue.severity} disabled={change.isPending} onChange={(severity) => change.mutate({ severity })} />
        <AssigneeMenu value={issue.assignee} disabled={change.isPending} onChange={(assignee) => change.mutate({ assignee })} />
        {issue.tags.map((tag) => (
          <Badge key={tag}>{tag}</Badge>
        ))}
      </div>
    </div>
  )
}

/** The bars of an issue. Below them stands when it was seen last, or the time and number of the bar under the pointer. */
function Volume({ issue, timezone, withFirst }: { issue: ListedIssue; timezone: string; withFirst: boolean }) {
  const [hovered, setHovered] = useState<Bucket | null>(null)
  return (
    <div className="w-56 max-w-full">
      <VolumeBars buckets={issue.aggregations.volume_buckets} timezone={timezone} height="h-16" onHover={setHovered}>
        <figcaption className="mt-1 flex h-4 justify-between gap-2 text-xs whitespace-nowrap text-muted tabular-nums">
          {hovered ? (
            <>
              <span>{formatDateTime(hovered.label, timezone)}</span>
              <span className="font-medium text-text">{formatNumber(hovered.value)}</span>
            </>
          ) : withFirst ? (
            <>
              <TimeAgo value={issue.first_seen} />
              <span aria-hidden>→</span>
              <TimeAgo value={issue.last_seen} />
            </>
          ) : (
            <span className="ml-auto">
              <TimeAgo value={issue.last_seen} />
            </span>
          )}
        </figcaption>
      </VolumeBars>
    </div>
  )
}

interface SelectionBarProps {
  issues: ListedIssue[]
  scope: LinkScope
  onDone: () => void
  onHide: (ids: readonly string[]) => void
}

const MARKS = { active: 'Active', resolved: 'Resolved', suppressed: 'Suppressed' } as const

function SelectionBar({ issues, scope, onDone, onHide }: SelectionBarProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [merging, setMerging] = useState(false)
  const ids = issues.map(({ id }) => id)
  const change = useChange(ids, onDone)
  // The oldest one stays, with its first date and its address.
  const [into, ...others] = issues.toSorted((a, b) => a.first_seen.localeCompare(b.first_seen))
  const merge = useMutation({
    mutationFn: () =>
      mergeIssues(
        team.id,
        into?.id ?? '',
        others.map(({ id }) => id),
      ),
    onSuccess: async () => {
      await refreshIssues(client, team.id)
      setMerging(false)
      toast.success('Issues merged')
      onDone()
    },
  })
  const same = issues.every(({ status }) => status === issues[0]?.status) ? issues[0]?.status : undefined
  const openAll = () => {
    // In one click, or browsers block all but the first.
    const blocked = issues.filter(({ id }) => {
      const query = new URLSearchParams()
      if (scope.date_from !== undefined) query.set('date_from', scope.date_from)
      if (scope.date_to !== undefined) query.set('date_to', scope.date_to)
      return window.open(`/project/${team.id}/error_tracking/${id}?${query.toString()}`, '_blank') === null
    })
    if (blocked.length > 0) toast.error('The browser has blocked new tabs', 'Allow pop-ups for this page and try again.')
  }
  const merger = (
    <Button icon={<GitMerge size={14} aria-hidden />} disabled={others.length === 0} onClick={() => setMerging(true)}>
      Merge
    </Button>
  )
  return (
    <div className="mb-3">
      <BulkBar count={issues.length} onClear={onDone}>
        <Button icon={<ExternalLink size={14} aria-hidden />} onClick={openAll}>
          Open all
        </Button>
        {others.length === 0 ? (
          <Tooltip content="Select at least two issues to merge">
            <span tabIndex={0} className="inline-flex rounded-md">
              {merger}
            </span>
          </Tooltip>
        ) : (
          merger
        )}
        <Select
          inline
          aria-label="Mark as"
          placeholder="Mark as"
          options={STATUSES.map((value) => ({ value, label: MARKS[value] }))}
          {...(same !== undefined && { value: same })}
          onChange={(status) => change.mutate({ status })}
        />
        <AssigneeMenu size="md" label="Assign" value={null} onChange={(assignee) => change.mutate({ assignee })} />
        {issues.some(({ assignee }) => assignee !== null) && (
          <Button onClick={() => change.mutate({ assignee: null })}>Unassign</Button>
        )}
        <span className="flex-1" />
        <Button variant="ghost" icon={<EyeOff size={14} aria-hidden />} onClick={() => onHide(ids)}>
          Hide from search
        </Button>
      </BulkBar>
      <ConfirmDialog
        open={merging}
        onOpenChange={setMerging}
        title={`Merge ${issues.length} issues?`}
        confirmLabel="Merge issues"
        onConfirm={() => merge.mutate()}
        pending={merge.isPending}
        error={merge.error}
      >
        All exceptions go to <strong>{into?.name}</strong>, the oldest of them. You can split it again later on its page.
      </ConfirmDialog>
    </div>
  )
}
