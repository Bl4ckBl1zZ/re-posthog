import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ChevronDown, CirclePlay, Ellipsis, Pencil, Plus, Split, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuChoice, MenuItem } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { PersonName } from '@/features/persons/person-name'
import { formatDateTime, formatNumber } from '@/lib/format'

import {
  changeIssues,
  eventsQuery,
  type IssueChange,
  type IssueDetail,
  type IssueEvent,
  issueQuery,
  type IssueNumbers,
  numbersQuery,
  refreshIssues,
  renameIssue,
  type Scope,
  splitIssue,
  STATUSES,
  tagIssue,
  tagsQuery,
} from './api'
import { AssigneeMenu, SeverityMenu, STATUS_LABELS, StatusBadge, VolumeBars } from './parts'
import { ScopeBar, scopeOf } from './scope-bar'
import { readExceptions, StackTrace, stackText } from './stack'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking/$issueId')

export function IssuePage() {
  const { team } = useCurrentProject()
  const { issueId } = route.useParams()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const issue = useQuery(issueQuery(team.id, issueId))
  if (issue.error && !issue.data) {
    const isMissing = issue.error instanceof ApiError && [400, 404].includes(issue.error.status)
    return (
      <ErrorState
        isPage
        error={issue.error}
        {...(isMissing ? { title: 'There is no such issue' } : { onRetry: () => void issue.refetch() })}
      />
    )
  }
  if (!issue.data) return <LoadingState />
  return (
    <>
      <Header issue={issue.data} />
      <Tags issue={issue.data} />
      <ScopeBar
        search={search}
        onChange={(change) => void navigate({ search: (before) => ({ ...before, ...change }), replace: true })}
      />
      <Body key={issue.data.id} issue={issue.data} scope={scopeOf(search)} />
    </>
  )
}

function Header({ issue }: { issue: IssueDetail }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [dialog, setDialog] = useState<'rename' | 'split' | null>(null)
  const change = useMutation({
    mutationFn: (next: IssueChange) => changeIssues(team.id, [issue.id], next),
    onSuccess: () => refreshIssues(client, team.id),
    onError: (error) => toast.error('Could not change the issue', error.message),
  })
  return (
    <>
      <PageHeader
        title={issue.name || 'Unknown error'}
        description={issue.description}
        back={
          <Link to="/project/$teamId/error_tracking" params={{ teamId: team.id }} className="hover:text-text">
            Error tracking
          </Link>
        }
        actions={
          <>
            <AssigneeMenu value={issue.assignee} onChange={(assignee) => change.mutate({ assignee })} />
            <SeverityMenu value={issue.severity} onChange={(severity) => change.mutate({ severity })} />
            <Menu
              align="end"
              trigger={
                <Button aria-label={`Status: ${STATUS_LABELS[issue.status]}`}>
                  <StatusBadge status={issue.status} />
                  <ChevronDown size={14} aria-hidden />
                </Button>
              }
            >
              <MenuChoice
                label="Status"
                value={issue.status}
                options={STATUSES.map((value) => ({ value, label: STATUS_LABELS[value] }))}
                onChange={(next) => {
                  const status = STATUSES.find((value) => value === next)
                  if (status) change.mutate({ status })
                }}
              />
            </Menu>
            <Menu align="end" trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
              <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => setDialog('rename')}>
                Rename
              </MenuItem>
              <MenuItem
                icon={<Split size={14} aria-hidden />}
                disabled={issue.fingerprints.length < 2}
                onSelect={() => setDialog('split')}
              >
                Split
              </MenuItem>
            </Menu>
            {issue.status !== 'resolved' && (
              <Button variant="primary" loading={change.isPending} onClick={() => change.mutate({ status: 'resolved' })}>
                Resolve
              </Button>
            )}
          </>
        }
      />
      {issue.status === 'suppressed' && (
        <div className="mb-3">
          <Banner tone="warning">New exceptions of this issue are dropped and not stored.</Banner>
        </div>
      )}
      <RenameDialog issue={issue} open={dialog === 'rename'} onClose={() => setDialog(null)} />
      <SplitDialog issue={issue} open={dialog === 'split'} onClose={() => setDialog(null)} />
    </>
  )
}

function Tags({ issue }: { issue: IssueDetail }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [isAdding, setIsAdding] = useState(false)
  const all = useQuery({ ...tagsQuery(team.id), enabled: isAdding }).data ?? []
  const others = all.filter((tag) => !issue.tags.includes(tag))
  const add = useMutation({
    mutationFn: ({ tag }: { tag: string }) => tagIssue(team.id, issue.id, 'add_tag', tag),
    onSuccess: async () => {
      await refreshIssues(client, team.id)
      setIsAdding(false)
    },
  })
  const remove = useMutation({
    mutationFn: (tag: string) => tagIssue(team.id, issue.id, 'remove_tag', tag),
    onSuccess: () => refreshIssues(client, team.id),
    onError: (error) => toast.error('Could not remove the tag', error.message),
  })
  return (
    <div className="mb-3 flex flex-wrap items-center gap-1">
      {issue.tags.length > 0 && (
        <ul aria-label="Tags" className="flex flex-wrap items-center gap-1">
          {issue.tags.map((tag) => (
            <li key={tag} className="flex items-center">
              <Badge>{tag}</Badge>
              <IconButton
                label={`Remove tag ${tag}`}
                icon={<X size={12} aria-hidden />}
                disabled={remove.isPending}
                onClick={() => remove.mutate(tag)}
              />
            </li>
          ))}
        </ul>
      )}
      <Button variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setIsAdding(true)}>
        Add tag
      </Button>
      <Dialog open={isAdding} onOpenChange={setIsAdding} title="Add tag">
        <Form onSubmit={add.mutate} error={add.error}>
          <TextField name="tag" label="Tag" required maxLength={128} />
          {others.length > 0 && (
            <div role="group" aria-label="Tags of this project" className="flex flex-wrap gap-1">
              {others.map((tag) => (
                <Button key={tag} disabled={add.isPending} onClick={() => add.mutate({ tag })}>
                  {tag}
                </Button>
              ))}
            </div>
          )}
          <DialogActions>
            <Button onClick={() => setIsAdding(false)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={add.isPending}>
              Add
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </div>
  )
}

interface IssueDialogProps {
  issue: IssueDetail
  open: boolean
  onClose: () => void
}

function RenameDialog({ issue, open, onClose }: IssueDialogProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const rename = useMutation({
    mutationFn: (body: { name: string; description: string }) => renameIssue(team.id, issue.id, body),
    onSuccess: async () => {
      await refreshIssues(client, team.id)
      onClose()
    },
  })
  return (
    <Dialog open={open} onOpenChange={onClose} title="Rename issue">
      <Form onSubmit={rename.mutate} error={rename.error}>
        <TextField name="name" label="Name" defaultValue={issue.name} required maxLength={400} />
        <TextField name="description" label="Description" defaultValue={issue.description} />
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

function SplitDialog({ issue, open, onClose }: IssueDialogProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [picked, setPicked] = useState<readonly string[]>([])
  const split = useMutation({
    mutationFn: () => splitIssue(team.id, issue.id, picked),
    onSuccess: async ({ new_issue_ids }) => {
      await refreshIssues(client, team.id)
      setPicked([])
      toast.success(new_issue_ids.length === 1 ? 'One new issue made' : `${new_issue_ids.length} new issues made`)
      onClose()
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={onClose}
      title="Split issue"
      description="Each fingerprint that you pick gets an issue of its own. At least one has to stay."
    >
      <div className="flex flex-col gap-3">
        {issue.fingerprints.map(({ fingerprint, first_seen }) => (
          <Checkbox
            key={fingerprint}
            label={<span className="font-mono text-xs wrap-anywhere">{fingerprint}</span>}
            hint={`First seen ${formatDateTime(first_seen, team.timezone)}`}
            checked={picked.includes(fingerprint)}
            onChange={(on) =>
              setPicked(on ? [...picked, fingerprint] : picked.filter((other) => other !== fingerprint))
            }
          />
        ))}
        {split.error && <Banner tone="danger">{split.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={picked.length === 0 || picked.length >= issue.fingerprints.length}
            loading={split.isPending}
            onClick={() => split.mutate()}
          >
            Split
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

function Body({ issue, scope }: { issue: IssueDetail; scope: Scope }) {
  const { team } = useCurrentProject()
  const numbers = useQuery(numbersQuery(team.id, issue.id, scope))
  const events = useInfiniteQuery(eventsQuery(team.id, issue.id, scope))
  const [selected, setSelected] = useState<string | null>(null)
  const rows = events.data?.pages.flatMap(({ results }) => results)
  const event = rows?.find(({ uuid }) => uuid === selected) ?? rows?.[0]

  const columns: Column<IssueEvent>[] = [
    {
      id: 'time',
      header: `Time (${team.timezone})`,
      cell: (row) => (
        <button
          type="button"
          aria-pressed={row.uuid === event?.uuid}
          onClick={() => setSelected(row.uuid)}
          className="rounded-sm whitespace-nowrap text-accent tabular-nums hover:underline"
        >
          {formatDateTime(row.timestamp, team.timezone)}
        </button>
      ),
    },
    {
      id: 'person',
      header: 'Person',
      belowOnPhone: true,
      cell: (row) => <PersonName teamId={team.id} distinctId={row.distinct_id} />,
    },
    { id: 'page', header: 'Page', belowOnPhone: true, cell: ({ properties }) => <PagePath url={properties.$current_url} /> },
    { id: 'browser', header: 'Browser', belowOnPhone: true, cell: ({ properties }) => <Text value={properties.$browser} /> },
    { id: 'release', header: 'Release', belowOnPhone: true, cell: ({ properties }) => <Text value={releaseOf(properties)} /> },
    {
      id: 'recording',
      header: 'Recording',
      cell: (row) => (row.has_recording ? <Recording event={row} /> : <span className="text-muted">None</span>),
    },
  ]

  return (
    <div className="flex flex-col gap-4 xl:flex-row xl:items-start">
      <div className="flex min-w-0 flex-1 flex-col gap-4">
        {events.error && !rows ? (
          <ErrorState error={events.error} onRetry={() => void events.refetch()} />
        ) : rows && !event ? (
          <Panel>
            <EmptyState title="No exceptions in this time">Pick a longer time to see older ones.</EmptyState>
          </Panel>
        ) : event ? (
          <EventPanel event={event} />
        ) : (
          <LoadingState />
        )}
        <Panel title="Exceptions" flush>
          <DataTable
            label="Exceptions"
            columns={columns}
            rows={rows}
            rowKey={({ uuid }) => uuid}
            selectedKey={event?.uuid ?? null}
            error={events.isFetchNextPageError ? null : events.error}
            more={{
              hasMore: events.hasNextPage,
              isLoading: events.isFetchingNextPage,
              error: events.isFetchNextPageError ? events.error : null,
              load: () => void events.fetchNextPage(),
            }}
          />
        </Panel>
      </div>
      <aside aria-label="Summary" className="flex min-w-0 flex-col gap-4 xl:w-96 xl:shrink-0">
        {numbers.error && !numbers.data ? (
          <ErrorState error={numbers.error} onRetry={() => void numbers.refetch()} />
        ) : numbers.data ? (
          <Summary issue={issue} numbers={numbers.data} timezone={team.timezone} />
        ) : (
          <LoadingState />
        )}
      </aside>
    </div>
  )
}

/** The host is the same in most rows, and would leave no room for the others. */
function PagePath({ url }: { url: unknown }) {
  const parsed = typeof url === 'string' ? URL.parse(url) : null
  return parsed ? (
    <span title={parsed.href} className="wrap-anywhere">
      {parsed.pathname}
    </span>
  ) : (
    <Text value={url} />
  )
}

const Text = ({ value }: { value: unknown }) =>
  typeof value === 'string' && value !== '' ? <span className="wrap-anywhere">{value}</span> : null

/** Opens at the time of the error. */
function Recording({ event }: { event: IssueEvent }) {
  const { team } = useCurrentProject()
  return (
    <Link
      to="/project/$teamId/replay/$sessionId"
      params={{ teamId: team.id, sessionId: event.session_id ?? '' }}
      search={{ at: event.timestamp }}
      className="inline-flex items-center gap-1 rounded-sm text-accent hover:underline"
    >
      <CirclePlay size={14} aria-hidden />
      Watch
    </Link>
  )
}

/** Name and version of the app, if the server found them. */
function releaseOf({ $exception_release: release }: Record<string, unknown>): string | undefined {
  if (typeof release !== 'object' || release === null) return undefined
  const { project, version } = release as { project?: unknown; version?: unknown }
  return [project, version].filter((part) => typeof part === 'string').join(' ')
}

type EventTab = 'stack' | 'properties'

function EventPanel({ event }: { event: IssueEvent }) {
  const { team } = useCurrentProject()
  const [tab, setTab] = useState<EventTab>('stack')
  const exceptions = readExceptions(event.properties)
  const { $exception_list: _, ...properties } = event.properties
  return (
    <Panel
      title={formatDateTime(event.timestamp, team.timezone)}
      description={<PersonName teamId={team.id} distinctId={event.distinct_id} />}
      actions={
        <>
          {event.has_recording && <Recording event={event} />}
          <CopyButton text={stackText(exceptions)} label="Copy stack trace" />
        </>
      }
    >
      <Tabs
        label="Exception"
        value={tab}
        onChange={setTab}
        tabs={[
          {
            value: 'stack',
            label: 'Stack trace',
            content: (
              <div className="rounded-md border border-line">
                <StackTrace key={event.uuid} exceptions={exceptions} />
              </div>
            ),
          },
          {
            value: 'properties',
            label: 'Properties',
            content: <CodeBlock code={JSON.stringify(properties, null, 2)} label="Properties" />,
          },
        ]}
      />
    </Panel>
  )
}

const BREAKDOWN_LABELS: Record<string, string> = {
  $browser: 'Browser',
  $os: 'Operating system',
  $device_type: 'Device',
  $geoip_country_code: 'Country',
  $pathname: 'Path',
  $lib: 'Library',
}

interface SummaryProps {
  issue: IssueDetail
  numbers: IssueNumbers
  timezone: string
}

function Summary({ issue, numbers, timezone }: SummaryProps) {
  const totals = [
    ['Exceptions', numbers.occurrences],
    ['Users', numbers.users],
    ['Sessions', numbers.sessions],
  ] as const
  const shares = Object.entries(BREAKDOWN_LABELS).flatMap(([key, label]) => {
    const values = numbers.breakdowns[key] ?? []
    return values.length > 0 ? [{ key, label, values }] : []
  })
  return (
    <>
      <Panel title="Volume">
        <dl className="mb-4 grid grid-cols-3 gap-2">
          {totals.map(([label, value]) => (
            <div key={label}>
              <dt className="text-xs text-muted">{label}</dt>
              <dd className="text-lg font-semibold tabular-nums">{formatNumber(value)}</dd>
            </div>
          ))}
        </dl>
        <VolumeBars buckets={numbers.volume_buckets} timezone={timezone} />
        <dl className="mt-4 grid grid-cols-[6rem_1fr] gap-y-1">
          <dt className="text-muted">First seen</dt>
          <dd>
            <TimeAgo value={issue.first_seen} />
          </dd>
          <dt className="text-muted">Last seen</dt>
          <dd>
            <TimeAgo value={numbers.last_seen} empty="Not in this time" />
          </dd>
        </dl>
      </Panel>
      {shares.length > 0 && (
        <Panel title="Where it happens">
          <div className="flex flex-col gap-4">
            {shares.map(({ key, label, values }) => (
              <Shares key={key} label={label} values={values} total={numbers.occurrences} />
            ))}
          </div>
        </Panel>
      )}
    </>
  )
}

function Shares({ label, values, total }: { label: string; values: { value: string; count: number }[]; total: number }) {
  return (
    <section aria-label={label}>
      <h3 className="mb-1 text-xs font-medium text-muted">{label}</h3>
      <ul className="flex flex-col gap-1">
        {values.slice(0, 5).map(({ value, count }) => {
          const share = `${Math.round((count / Math.max(1, total)) * 100)}%`
          return (
            <li key={value} className="relative flex items-baseline justify-between gap-2 rounded-sm px-2 py-0.5">
              <span aria-hidden className="absolute inset-y-0 left-0 rounded-sm bg-accent-soft" style={{ width: share }} />
              <span className="relative min-w-0 wrap-anywhere">{value}</span>
              <span className="relative text-xs tabular-nums">{share}</span>
            </li>
          )
        })}
      </ul>
    </section>
  )
}
