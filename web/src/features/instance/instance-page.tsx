import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { RotateCcw, X } from 'lucide-react'
import type { ReactNode } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner, type Tone } from '@/components/banner'
import { IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatNumber } from '@/lib/format'

import {
  cancelJob,
  type InstanceStatus,
  type Job,
  type JobCount,
  jobCountsQuery,
  jobsQuery,
  type JobState,
  retryJob,
  statusQuery,
} from './api'
import { Deletions } from './deletions'
import { formatBytes, formatSeconds, warnings } from './values'

const route = getRouteApi('/signed-in/project/$teamId/instance')

export function InstancePage() {
  // The server refuses everyone else. This only says it in a nicer way.
  const isAdmin = useMe().is_staff === true
  return (
    <>
      <PageHeader title="System status" description="The state of this installation, for those who run it." />
      {isAdmin ? <Content /> : <Banner>Only administrators of the whole installation can see this page.</Banner>}
    </>
  )
}

function Content() {
  const { tab = 'overview' } = route.useSearch()
  const navigate = route.useNavigate()
  return (
    <Tabs
      label="System status"
      value={tab}
      onChange={(next) => void navigate({ search: { tab: next === 'overview' ? undefined : next } })}
      tabs={[
        { value: 'overview', label: 'System overview', content: <Overview /> },
        { value: 'metrics', label: 'Internal metrics', content: <Metrics /> },
        { value: 'deletions', label: 'Deleted projects', content: <Deletions /> },
      ]}
    />
  )
}

function Overview() {
  const status = useQuery(statusQuery)
  if (status.data) {
    return (
      <div className="flex flex-col gap-5">
        <Status status={status.data} />
      </div>
    )
  }
  return status.error ? <ErrorState error={status.error} onRetry={() => void status.refetch()} /> : <LoadingState />
}

function Metrics() {
  return (
    <div className="flex flex-col gap-5">
      <Jobs />
      <Panel
        title="Prometheus"
        description="All numbers of the server. Needs a personal API key with all access from an administrator of the installation."
      >
        <CodeBlock
          label="Example"
          code={`curl ${window.location.origin}/_metrics \\\n  -H 'Authorization: Bearer <your key>'`}
        />
      </Panel>
    </div>
  )
}

function Facts({ facts }: { facts: [string, ReactNode][] }) {
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1">
      {facts.map(([name, value]) => (
        <div key={name} className="contents">
          <dt className="text-muted">{name}</dt>
          <dd className="wrap-anywhere">{value}</dd>
        </div>
      ))}
    </dl>
  )
}

const LEVELS: Record<string, { label: string; tone: Tone }> = {
  ok: { label: 'Fine', tone: 'success' },
  warning: { label: 'Half full', tone: 'warning' },
  critical: { label: 'Nearly full', tone: 'danger' },
  full: { label: 'Full', tone: 'danger' },
}

const TABLES: Column<InstanceStatus['tables'][number]>[] = [
  { id: 'name', header: 'Table', cell: ({ name }) => name, sortValue: ({ name }) => name },
  { id: 'database', header: 'Database', belowOnPhone: true, cell: ({ database }) => database, sortValue: ({ database }) => database },
  { id: 'rows', header: 'Rows', align: 'right', cell: ({ rows }) => formatNumber(rows), sortValue: ({ rows }) => rows },
  {
    id: 'size',
    header: 'Size',
    align: 'right',
    cell: ({ size_bytes }) => formatBytes(size_bytes),
    sortValue: ({ size_bytes }) => size_bytes,
  },
]

function Status({ status }: { status: InstanceStatus }) {
  const { ingestion, recordings, persons } = status
  const size = (bytes: number | null | undefined) => (bytes == null ? '' : `, ${formatBytes(bytes)}`)
  return (
    <>
      {warnings(status).map((text) => (
        <Banner key={text} tone="danger">
          {text}
        </Banner>
      ))}
      <div className="grid gap-5 lg:grid-cols-2">
        <Panel title="Versions">
          <Facts
            facts={[
              ['Server', status.version],
              ['Web app', status.web_version],
              ['Postgres', status.postgres.version ? status.postgres.version + size(status.postgres.size_bytes) : 'No answer'],
              [
                'ClickHouse',
                status.clickhouse.version ? status.clickhouse.version + size(status.clickhouse.size_bytes) : 'No answer',
              ],
              ['E-mail', status.can_send_mail ? 'Set up' : 'Not set up'],
              ['Files', status.files_in === 's3' ? 'In S3' : 'On the disk'],
              [
                'Countries and cities',
                status.places.database
                  ? `${status.places.database}${status.places.made_at ? ` of ${new Date(status.places.made_at * 1000).toISOString().slice(0, 10)}` : ''}, ${status.places.is_built_in ? 'built in' : 'your file'}`
                  : 'No file',
              ],
            ]}
          />
        </Panel>
        <Panel title="Ingestion" description="How far the databases are behind what came in.">
          <Facts
            facts={[
              ['Events', `${formatNumber(ingestion.ingest.records)} waiting, ${formatSeconds(ingestion.ingest.seconds)}`],
              ...(recordings
                ? [
                    [
                      'Recordings',
                      `${formatNumber(recordings.lag_records)} waiting, ${formatSeconds(recordings.lag_seconds)}`,
                    ] as [string, ReactNode],
                  ]
                : []),
              ['Persons', `${formatNumber(persons.waiting_rows)} waiting, ${formatSeconds(persons.lag_seconds)}`],
              ['Stored since the start', formatNumber(ingestion.events_stored)],
              ['Set aside', formatNumber(ingestion.events_parked)],
              [
                'Exceptions without source maps yet',
                `${formatNumber(ingestion.exceptions_waiting)} waiting, ${formatSeconds(ingestion.exceptions_waiting_seconds)}`,
              ],
              ['Lost records', formatNumber(ingestion.records_lost)],
            ]}
          />
        </Panel>
        <Panel title="Log on disk" description="What came in is kept here until the databases have it.">
          <Facts
            facts={status.log.map((stream) => {
              const level = LEVELS[stream.level]
              return [
                stream.stream === 'replay' ? 'Recordings' : 'Events',
                <span key={stream.stream} className="flex flex-wrap items-center gap-2">
                  {level && <Badge tone={level.tone}>{level.label}</Badge>}
                  {formatBytes(stream.size_bytes)}, {formatBytes(stream.waiting_bytes)} waiting, room for{' '}
                  {formatBytes(stream.room_bytes)}
                </span>,
              ]
            })}
          />
        </Panel>
        <Panel title="Disks">
          <Facts
            facts={status.disks.map(({ name, free_bytes, total_bytes }) => [
              name === 'data' ? 'Server' : name,
              `${formatBytes(free_bytes)} free of ${formatBytes(total_bytes)}`,
            ])}
          />
        </Panel>
      </div>
      <Panel title="Largest tables" flush>
        <DataTable
          label="Largest tables"
          columns={TABLES}
          rows={status.tables}
          rowKey={({ database, name }) => `${database}.${name}`}
          defaultSort={{ column: 'size', descending: true }}
        />
      </Panel>
    </>
  )
}

const STATES: { value: JobState; label: string }[] = [
  { value: 'failed', label: 'Failed' },
  { value: 'ready', label: 'Waiting' },
  { value: 'running', label: 'Running' },
  { value: 'done', label: 'Done' },
]

/** One row for each kind, with a number for each state. */
function byKind(counts: JobCount[]) {
  const kinds = new Map<string, { kind: string; late: number } & Record<JobState, number>>()
  for (const { kind, state, jobs, late_seconds } of counts) {
    const row = kinds.get(kind) ?? { kind, late: 0, ready: 0, running: 0, done: 0, failed: 0 }
    row[state] = jobs
    row.late = Math.max(row.late, late_seconds ?? 0)
    kinds.set(kind, row)
  }
  return [...kinds.values()]
}

const KINDS: Column<ReturnType<typeof byKind>[number]>[] = [
  { id: 'kind', header: 'Kind', cell: ({ kind }) => <code className="font-mono text-xs">{kind}</code>, sortValue: ({ kind }) => kind },
  ...STATES.map(
    ({ value, label }): Column<ReturnType<typeof byKind>[number]> => ({
      id: value,
      header: label,
      align: 'right',
      cell: (row) => formatNumber(row[value]),
      sortValue: (row) => row[value],
    }),
  ),
  { id: 'late', header: 'Late', align: 'right', cell: ({ late }) => formatSeconds(late), sortValue: ({ late }) => late },
]

function Jobs() {
  const { state = 'failed', kind } = route.useSearch()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const counts = useQuery(jobCountsQuery)
  const jobs = useQuery(jobsQuery(state, kind))
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['instance'] })
  const failed = (error: Error) => void toast.error(error.message)
  const retry = useMutation({ mutationFn: retryJob, onSuccess: refresh, onError: failed })
  const cancel = useMutation({ mutationFn: cancelJob, onSuccess: refresh, onError: failed })
  const kinds = counts.data && byKind(counts.data)

  const columns: Column<Job>[] = [
    { id: 'kind', header: 'Job', cell: (job) => <code className="font-mono text-xs">{job.kind}</code> },
    { id: 'attempt', header: 'Attempts', align: 'right', belowOnPhone: true, cell: (job) => `${job.attempt} of ${job.max_attempts}` },
    {
      id: 'time',
      header: state === 'ready' ? 'Due' : 'Time',
      belowOnPhone: true,
      cell: (job) => <TimeAgo value={state === 'ready' ? job.run_at : (job.finished_at ?? job.created_at)} />,
    },
    {
      id: 'error',
      header: 'Last error',
      belowOnPhone: true,
      cell: (job) => <span className="wrap-anywhere">{job.last_error}</span>,
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (job) => (
        <span className="inline-flex gap-1">
          {(state === 'failed' || state === 'ready') && (
            <IconButton
              size="sm"
              label={`Run ${job.kind} ${job.id} now`}
              icon={<RotateCcw size={14} aria-hidden />}
              onClick={() => retry.mutate(job.id)}
            />
          )}
          {(state === 'ready' || state === 'running') && (
            <IconButton
              size="sm"
              label={`Stop ${job.kind} ${job.id}`}
              icon={<X size={14} aria-hidden />}
              onClick={() => cancel.mutate(job.id)}
            />
          )}
        </span>
      ),
    },
  ]

  return (
    <>
      <Panel title="Jobs" description="Work in the background, by kind." flush>
        <DataTable
          label="Jobs by kind"
          columns={KINDS}
          rows={kinds}
          rowKey={(row) => row.kind}
          error={counts.error}
          onRetry={() => void counts.refetch()}
          defaultSort={{ column: 'failed', descending: true }}
        />
      </Panel>
      <Panel
        title="Latest jobs"
        flush
        actions={
          <div className="flex flex-wrap gap-2">
            <Select
              aria-label="State"
              inline
              options={STATES}
              value={state}
              onChange={(next) => void navigate({ search: { tab: 'metrics', state: next, kind } })}
            />
            <Select
              aria-label="Kind"
              inline
              options={[
                { value: '', label: 'All kinds' },
                ...(kinds ?? []).map((row) => ({ value: row.kind, label: row.kind })),
              ]}
              value={kind ?? ''}
              onChange={(next) => void navigate({ search: { tab: 'metrics', state, kind: next || undefined } })}
            />
          </div>
        }
      >
        <DataTable
          label="Latest jobs"
          columns={columns}
          rows={jobs.data}
          rowKey={({ id }) => id}
          error={jobs.error}
          onRetry={() => void jobs.refetch()}
          empty={<EmptyState title="None">There are no such jobs.</EmptyState>}
        />
      </Panel>
    </>
  )
}
