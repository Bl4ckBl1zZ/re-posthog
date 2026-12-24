import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { Ban, CalendarClock, RefreshCw, RotateCw } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatDateTime, formatNumber, plural } from '@/lib/format'
import { fromLocalInput } from '@/lib/zoned'

import {
  type Backfill,
  backfillsQuery,
  type BatchExport,
  cancelBackfill,
  cancelRun,
  exportKeys,
  type ExportRun,
  getRuns,
  retryRun,
  RUN_STATES,
  type RunFilters,
  type RunState,
  startBackfill,
} from './api'
import { formatBytes } from './bytes'
import { StatePicker, statesOf } from './deliveries'
import { authorName, RunBadge, runLabel } from './parts'
import type { ExportSearch } from './routes'

const LABELS = Object.fromEntries(RUN_STATES.map((state) => [state, runLabel(state)])) as Record<RunState, string>
const isOpen = (status: RunState) => status === 'waiting' || status === 'running'

interface PartProps {
  saved: BatchExport
  search: ExportSearch
  change: (next: ExportSearch) => void
}

/** What is asked before something is done to one run. */
type Question = { kind: 'retry' | 'cancel'; run: ExportRun } | null

/** One line for each file. */
export function Runs({ saved, search, change }: PartProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [question, setQuestion] = useState<Question>(null)
  const states = statesOf(search.status, RUN_STATES)
  const filters: RunFilters = {
    status: states.length > 0 ? states.join(',') : undefined,
    date_from: search.from,
    date_to: search.to,
    latest: search.latest || undefined,
    backfill: search.backfill,
  }
  const runs = useInfiniteQuery({
    queryKey: [...exportKeys(teamId), saved.id, 'runs', filters],
    queryFn: ({ pageParam, signal }) => getRuns(teamId, saved.id, filters, pageParam, signal),
    initialPageParam: 0,
    getNextPageParam: ({ next }) => next,
  })
  const act = useMutation({
    mutationFn: ({ kind, run }: { kind: 'retry' | 'cancel'; run: ExportRun }) => (kind === 'retry' ? retryRun : cancelRun)(teamId, saved.id, run.id),
    onSuccess: async (_, { kind }) => {
      setQuestion(null)
      toast.success(kind === 'retry' ? 'The file will be written again' : 'Run cancelled')
      await client.invalidateQueries({ queryKey: exportKeys(teamId) })
    },
  })
  const ask = (next: Question) => {
    act.reset()
    setQuestion(next)
  }
  const time = (value: string) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(value, saved.timezone)}</span>
  const columns: Column<ExportRun>[] = [
    { id: 'state', header: 'Status', cell: (row) => <RunBadge status={row.status} /> },
    { id: 'id', header: 'ID', align: 'right', belowOnPhone: true, cell: (row) => row.id },
    { id: 'from', header: 'Data interval start', belowOnPhone: true, cell: (row) => time(row.data_from) },
    { id: 'to', header: 'Data interval end', belowOnPhone: true, cell: (row) => time(row.data_to) },
    { id: 'rows', header: 'Events exported', align: 'right', belowOnPhone: true, cell: (row) => (row.rows === null ? '–' : formatNumber(row.rows)) },
    { id: 'bytes', header: 'Bytes exported', align: 'right', belowOnPhone: true, cell: (row) => (row.bytes === null ? '–' : formatBytes(row.bytes)) },
    { id: 'start', header: 'Run start', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} /> },
    { id: 'file', header: 'File or error', belowOnPhone: true, cell: (row) => <span className="line-clamp-2 wrap-anywhere" title={row.error ?? row.file ?? undefined}>{row.error ?? row.file ?? '–'}</span> },
    {
      id: 'act',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (row) =>
        isOpen(row.status) ? (
          <IconButton size="sm" label="Cancel run" icon={<Ban size={14} aria-hidden />} onClick={() => ask({ kind: 'cancel', run: row })} />
        ) : (
          <IconButton size="sm" label="Retry export" icon={<RotateCw size={14} aria-hidden />} onClick={() => ask({ kind: 'retry', run: row })} />
        ),
    },
  ]
  const isFiltered = states.length > 0 || search.from !== undefined || search.to !== undefined || search.backfill !== undefined
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button icon={<RefreshCw size={14} aria-hidden />} loading={runs.isRefetching} onClick={() => void runs.refetch()}>
          Refresh
        </Button>
        <Switch label="Show latest runs" checked={search.latest ?? false} onChange={(on) => change({ latest: on || undefined })} />
        <span className="flex-1" />
        {search.backfill !== undefined && (
          <Button size="sm" onClick={() => change({ backfill: undefined })}>
            Backfill {search.backfill} ✕
          </Button>
        )}
        <StatePicker all={RUN_STATES} labels={LABELS} value={states} onChange={(next) => change({ status: next.length === 0 ? undefined : next.join(',') })} />
        <DateRangePicker
          value={{ date_from: search.from ?? 'all', date_to: search.to ?? null }}
          onChange={({ date_from, date_to }) => change({ from: date_from === null || date_from === 'all' ? undefined : date_from, to: date_to ?? undefined })}
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable<ExportRun>
          label="Files"
          rows={runs.data?.pages.flatMap(({ results }) => results)}
          rowKey={(row) => row.id}
          error={runs.error}
          onRetry={() => void runs.refetch()}
          empty={
            isFiltered ? (
              <EmptyState
                title="No runs match these filters"
                action={<Button onClick={() => change({ status: undefined, from: undefined, to: undefined, backfill: undefined })}>Clear filters</Button>}
              />
            ) : (
              <EmptyState title="No runs yet">The first one starts when the current {saved.interval} is over. For older events, start a backfill.</EmptyState>
            )
          }
          columns={columns}
          more={{ hasMore: runs.hasNextPage, isLoading: runs.isFetchingNextPage, error: runs.isFetchNextPageError ? runs.error : null, load: () => void runs.fetchNextPage() }}
        />
      </div>
      <p className="text-muted">Times are in {saved.timezone}, and count when events were received.</p>
      <ConfirmDialog
        open={question !== null}
        onOpenChange={(open) => !open && setQuestion(null)}
        title={question?.kind === 'cancel' ? 'Cancel run?' : 'Retry export?'}
        confirmLabel={question?.kind === 'cancel' ? 'Cancel run' : 'Retry'}
        cancelLabel="Go back"
        onConfirm={() => question && act.mutate(question)}
        pending={act.isPending}
        error={act.error}
      >
        {question &&
          (question.kind === 'cancel'
            ? 'Its file is not written. You can retry it later.'
            : `The events from ${formatDateTime(question.run.data_from, saved.timezone)} to ${formatDateTime(question.run.data_to, saved.timezone)} are written again. The file is replaced.`)}
      </ConfirmDialog>
    </div>
  )
}

const BACKFILLS = {
  running: ['Running', 'info'],
  done: ['Done', 'success'],
  failed: ['Failed', 'danger'],
  cancelled: ['Cancelled', undefined],
} as const

function Progress({ backfill: { finished, runs } }: { backfill: Backfill }) {
  const part = runs === 0 ? 1 : finished / runs
  return (
    <span className="flex min-w-40 items-center gap-2">
      <span
        role="progressbar"
        aria-label="Progress"
        aria-valuenow={Math.round(part * 100)}
        aria-valuemin={0}
        aria-valuemax={100}
        className="h-1.5 w-24 overflow-hidden rounded-full bg-sunken"
      >
        <span className="block h-full bg-accent" style={{ width: `${part * 100}%` }} />
      </span>
      <span className="text-xs text-muted tabular-nums">
        ({formatNumber(finished)}/{plural(runs, 'run')})
      </span>
    </span>
  )
}

export function Backfills({ saved, change }: PartProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const backfills = useQuery(backfillsQuery(teamId, saved.id))
  const [isStarting, setStarting] = useState(false)
  const [cancelled, setCancelled] = useState<Backfill | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: exportKeys(teamId) })
  const cancel = useMutation({
    mutationFn: (id: number) => cancelBackfill(teamId, saved.id, id),
    onSuccess: async () => {
      setCancelled(null)
      toast.success('Backfill cancelled')
      await refresh()
    },
  })
  const time = (value: string) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(value, saved.timezone)}</span>
  const start = (
    <Button variant="primary" icon={<CalendarClock size={14} aria-hidden />} onClick={() => setStarting(true)}>
      Start backfill
    </Button>
  )
  const columns: Column<Backfill>[] = [
    {
      id: 'state',
      header: 'Status',
      cell: ({ status }) => {
        const [label, tone] = BACKFILLS[status]
        return tone ? <Badge tone={tone}>{label}</Badge> : <Badge>{label}</Badge>
      },
    },
    { id: 'progress', header: 'Progress', belowOnPhone: true, cell: (row) => <Progress backfill={row} /> },
    {
      id: 'id',
      header: 'ID',
      belowOnPhone: true,
      cell: (row) => (
        <button type="button" className="rounded-sm text-accent hover:underline" onClick={() => change({ tab: 'runs', backfill: row.id })} aria-label={`Runs of backfill ${row.id}`}>
          {row.id}
        </button>
      ),
    },
    { id: 'rows', header: 'Total events', align: 'right', belowOnPhone: true, cell: (row) => formatNumber(row.rows) },
    { id: 'from', header: 'Interval start', belowOnPhone: true, cell: (row) => time(row.data_from) },
    { id: 'to', header: 'Interval end', belowOnPhone: true, cell: (row) => time(row.data_to) },
    { id: 'by', header: 'Started by', belowOnPhone: true, cell: (row) => authorName(row.created_by) },
    { id: 'started', header: 'Started', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} /> },
    { id: 'finished', header: 'Finished', belowOnPhone: true, cell: (row) => <TimeAgo value={row.finished_at} empty="–" /> },
    {
      id: 'act',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (row) =>
        row.status === 'running' && (
          <IconButton
            size="sm"
            label="Cancel backfill"
            icon={<Ban size={14} aria-hidden />}
            onClick={() => {
              cancel.reset()
              setCancelled(row)
            }}
          />
        ),
    },
  ]
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button icon={<RefreshCw size={14} aria-hidden />} loading={backfills.isRefetching} onClick={() => void backfills.refetch()}>
          Refresh
        </Button>
        <span className="flex-1" />
        {start}
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable<Backfill>
          label="Backfills"
          rows={backfills.data}
          rowKey={(row) => row.id}
          error={backfills.error}
          onRetry={() => void backfills.refetch()}
          columns={columns}
          empty={<EmptyState title="No backfills yet">A backfill writes the files for events that came before the export was made.</EmptyState>}
        />
      </div>
      <Dialog open={isStarting} onOpenChange={setStarting} title="Start backfill">
        <StartBackfill saved={saved} onClose={() => setStarting(false)} onDone={refresh} />
      </Dialog>
      <ConfirmDialog
        open={cancelled !== null}
        onOpenChange={(open) => !open && setCancelled(null)}
        title="Cancel backfill?"
        confirmLabel="Cancel backfill"
        cancelLabel="Go back"
        onConfirm={() => cancelled && cancel.mutate(cancelled.id)}
        pending={cancel.isPending}
        error={cancel.error}
      >
        Files that are not written yet are left out. Those that are done stay.
      </ConfirmDialog>
    </div>
  )
}

function StartBackfill({ saved, onClose, onDone }: { saved: BatchExport; onClose: () => void; onDone: () => Promise<unknown> }) {
  const teamId = useTeamId()
  const isHourly = saved.interval === 'hour'
  const start = useMutation({
    mutationFn: ({ from, to }: { from: string; to: string }) => {
      const read = (local: string) => fromLocalInput(isHourly ? local : `${local}T00:00`, saved.timezone)
      // The whole last day belongs to it, also when it has 23 or 25 hours.
      const end = isHourly ? read(to) : read(new Date(Date.parse(`${to}T00:00:00Z`) + 86_400_000).toISOString().slice(0, 10))
      return startBackfill(teamId, saved.id, { from: read(from).toISOString(), to: end.toISOString() })
    },
    onSuccess: async ({ runs }) => {
      onClose()
      toast.success(`${plural(runs, 'file')} will be written`)
      await onDone()
    },
  })
  const type = isHourly ? 'datetime-local' : 'date'
  return (
    <Form<{ from: string; to: string }> onSubmit={start.mutate} error={start.error}>
      <p className="text-muted">The files are written one after the other. Those that exist already are written again. The normal files go on meanwhile.</p>
      {!saved.enabled && <Banner tone="warning">This export is paused. The backfill runs all the same.</Banner>}
      <TextField label="Start date" name="from" type={type} required hint={`In ${saved.timezone}. Counts when events were received.`} />
      <TextField label="End date" name="to" type={type} required {...(!isHourly && { hint: 'This day is part of it.' })} />
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" loading={start.isPending}>
          Schedule runs
        </Button>
      </DialogActions>
    </Form>
  )
}
