import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Bug, GitMerge } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { Sparkline } from '@/charts'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { PageHeader } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatCompact, plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import {
  changeIssues,
  type IssueChange,
  issuesQuery,
  type ListedIssue,
  mergeIssues,
  type Order,
  refreshIssues,
  SEVERITIES,
  type Status,
  STATUSES,
  tagsQuery,
} from './api'
import { AssigneeMenu, ErrorPages, SEVERITY_LABELS, SeverityBadge, STATUS_LABELS, StatusBadge, useAssignees } from './parts'
import type { ListSearch } from './routes'
import { ScopeBar, scopeOf } from './scope-bar'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking')

const STATUS_OPTIONS = [
  ...STATUSES.map((value) => ({ value, label: STATUS_LABELS[value] })),
  { value: 'all' as const, label: 'Every status' },
]
const SEVERITY_OPTIONS = [
  { value: '' as const, label: 'Any severity' },
  ...SEVERITIES.map((value) => ({ value, label: SEVERITY_LABELS[value] })),
]
const DEFAULT_STATUS: Status = 'active'
const NONE: ReadonlySet<string> = new Set()

export function IssuesPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { options, nameOf } = useAssignees()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim(), 400)
  const [picked, setPicked] = useState(NONE)
  const tags = useQuery(tagsQuery(team.id)).data ?? []
  const change = (next: ListSearch) => {
    setPicked(NONE)
    void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  }

  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, search: settled || undefined }), replace: true })
  }, [navigate, settled])

  const status = search.status ?? DEFAULT_STATUS
  const order = search.order ?? 'last_seen'
  const ascending = search.ascending ?? false
  const list = useInfiniteQuery(
    issuesQuery(team.id, {
      ...scopeOf(search),
      status: status === 'all' ? null : status,
      severity: search.severity ?? null,
      tag: search.tag ?? null,
      assignee: search.assignee === undefined ? null : Number(search.assignee),
      search: search.search ?? '',
      order_by: order,
      ascending,
    }),
  )
  const rows = list.data?.pages.flatMap(({ results }) => results)
  const chosen = rows?.filter(({ id }) => picked.has(id)) ?? []
  const toggle = (id: string) => {
    const next = new Set(picked)
    if (!next.delete(id)) next.add(id)
    setPicked(next)
  }

  const number = (id: Order, header: string, value: (issue: ListedIssue) => number, belowOnPhone = true): Column<ListedIssue> => ({
    id,
    header,
    align: 'right',
    belowOnPhone,
    sortValue: value,
    cell: (issue) => formatCompact(value(issue)),
  })
  const columns: Column<ListedIssue>[] = [
    {
      id: 'pick',
      header: 'Select',
      hideHeader: true,
      width: '2rem',
      cell: ({ id, name }) => (
        <input
          type="checkbox"
          aria-label={`Select ${name}`}
          checked={picked.has(id)}
          onChange={() => toggle(id)}
          className="block size-4 accent-accent"
        />
      ),
    },
    {
      id: 'issue',
      header: 'Issue',
      cell: (issue) => (
        <div className="max-w-xl sm:min-w-40">
          <Link
            to="/project/$teamId/error_tracking/$issueId"
            params={{ teamId: team.id, issueId: issue.id }}
            search={{
              date_from: search.date_from,
              date_to: search.date_to,
              filters: search.filters,
              external: search.external,
            }}
            className="rounded-sm font-medium wrap-anywhere text-accent hover:underline"
          >
            {issue.name || 'Unknown error'}
          </Link>
          <p className="line-clamp-2 text-muted wrap-anywhere">{issue.description}</p>
          <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-xs text-muted">
            {issue.severity && <SeverityBadge severity={issue.severity} />}
            {status === 'all' && <StatusBadge status={issue.status} />}
            {issue.tags.map((tag) => (
              <Badge key={tag}>{tag}</Badge>
            ))}
            {issue.source && <span className="font-mono wrap-anywhere">{issue.source}</span>}
            {issue.library && <span>{issue.library}</span>}
          </p>
        </div>
      ),
    },
    {
      id: 'volume',
      header: 'Volume',
      belowOnPhone: true,
      cell: ({ name, aggregations }) => (
        <Sparkline title={`${name}, volume`} data={aggregations.volume_buckets.map(({ value }) => value)} />
      ),
    },
    number('occurrences', 'Exceptions', ({ aggregations }) => aggregations.occurrences, false),
    number('users', 'Users', ({ aggregations }) => aggregations.users),
    number('sessions', 'Sessions', ({ aggregations }) => aggregations.sessions),
    { id: 'last_seen', header: 'Last seen', belowOnPhone: true, sortValue: (i) => i.last_seen, cell: (i) => <TimeAgo value={i.last_seen} /> },
    {
      id: 'first_seen',
      header: 'First seen',
      belowOnPhone: true,
      sortValue: (i) => i.first_seen,
      cell: (i) => <TimeAgo value={i.first_seen} />,
    },
    {
      id: 'assignee',
      header: 'Assignee',
      belowOnPhone: true,
      cell: ({ assignee }) => <span className={assignee ? undefined : 'text-muted'}>{nameOf(assignee)}</span>,
    },
  ]
  const isFiltered = [search.search, search.filters, search.assignee, search.severity, search.tag].some((one) => one !== undefined)

  return (
    <>
      <PageHeader title="Error tracking" description="Exceptions from your apps, grouped into issues." />
      <ErrorPages />
      <ScopeBar search={search} onChange={change}>
        <div className="w-full sm:w-64">
          <Input aria-label="Search issues" placeholder="Search issues" value={text} onValueChange={setText} />
        </div>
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
              ...[...new Set([...tags, ...(search.tag === undefined ? [] : [search.tag])])].map((tag) => ({
                value: tag,
                label: tag,
              })),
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
      </ScopeBar>
      {chosen.length > 0 && <BulkBar issues={chosen} onDone={() => setPicked(NONE)} />}
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Issues"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          error={list.isFetchNextPageError ? null : list.error}
          onRetry={() => void list.refetch()}
          sort={{ column: order, descending: !ascending }}
          onSortChange={({ column, descending }) =>
            change({ order: column as Order, ascending: descending ? undefined : true })
          }
          more={{
            hasMore: list.hasNextPage,
            isLoading: list.isFetchingNextPage,
            error: list.isFetchNextPageError ? list.error : null,
            load: () => void list.fetchNextPage(),
          }}
          empty={
            <EmptyState
              icon={<Bug size={20} aria-hidden />}
              title={isFiltered || status !== 'all' ? 'No issues match' : 'No exceptions yet'}
              action={
                <LinkButton to="/project/$teamId/settings/install" params={{ teamId: team.id }}>
                  How to send events
                </LinkButton>
              }
            >
              Turn on exception capture in your SDK, or call <code>captureException</code>. Try a longer time or another
              status if you expect issues here.
            </EmptyState>
          }
        />
      </div>
    </>
  )
}

function BulkBar({ issues, onDone }: { issues: ListedIssue[]; onDone: () => void }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [merging, setMerging] = useState(false)
  const ids = issues.map(({ id }) => id)
  const change = useMutation({
    mutationFn: (next: IssueChange) => changeIssues(team.id, ids, next),
    onSuccess: async () => {
      await refreshIssues(client, team.id)
      toast.success(`${plural(ids.length, 'issue')} changed`)
      onDone()
    },
    onError: (error) => toast.error('Could not change the issues', error.message),
  })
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
  return (
    <div
      role="group"
      aria-label="Selected issues"
      className="mb-3 flex flex-wrap items-center gap-2 rounded-lg border border-line bg-surface px-4 py-2"
    >
      <span className="mr-2 font-medium">{plural(issues.length, 'issue')} selected</span>
      <Button onClick={() => change.mutate({ status: 'resolved' })}>Resolve</Button>
      <Button onClick={() => change.mutate({ status: 'suppressed' })}>Suppress</Button>
      <Button onClick={() => change.mutate({ status: 'active' })}>Reopen</Button>
      <AssigneeMenu label="Assign" value={null} onChange={(assignee) => change.mutate({ assignee })} />
      {others.length > 0 && (
        <Button icon={<GitMerge size={14} aria-hidden />} onClick={() => setMerging(true)}>
          Merge
        </Button>
      )}
      <Button variant="ghost" onClick={onDone}>
        Clear
      </Button>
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
