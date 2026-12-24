import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { Copy, RefreshCw, RotateCw } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { TimeSeriesChart } from '@/charts'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { BulkBar } from '@/components/bulk-bar'
import { Button } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { PersonName } from '@/features/persons/person-card'
import { copyText } from '@/lib/clipboard'
import { type DateRange, parseRolling } from '@/lib/date-range'
import { formatNumber, plural } from '@/lib/format'
import { eventLabel } from '@/lib/labels'
import { useSearchText } from '@/lib/search-text'

import {
  type Delivery,
  DELIVERY_STATES,
  deliveryCountQuery,
  type DeliveryFilters,
  type DeliveryState,
  type Destination,
  destinationKeys,
  getDeliveries,
  metricsQuery,
  retryDeliveries,
} from './api'
import { linesOf } from './metrics'
import type { DestinationSearch } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/destinations/$destinationId')

const LABELS: Record<DeliveryState, string> = { pending: 'Waiting', sent: 'Success', failed: 'Failed', skipped: 'Skipped' }
const TONES = { pending: 'info', sent: 'success', failed: 'danger', skipped: 'warning' } as const

/** Several states, as text with commas in the address. */
export const statesOf = <State extends string>(text: string | undefined, all: readonly State[]) => all.filter((state) => text?.split(',').includes(state))

interface StatesProps<State extends string> {
  all: readonly State[]
  labels: Record<State, string>
  value: readonly State[]
  onChange: (states: State[]) => void
}

export function StatePicker<State extends string>({ all, labels, value, onChange }: StatesProps<State>) {
  const text = value.length === 0 || value.length === all.length ? 'All statuses' : value.map((state) => labels[state]).join(', ')
  return (
    <Popover label="Status" trigger={<Button>{text}</Button>}>
      <div role="group" aria-label="Status" className="flex flex-col gap-2 p-3">
        {all.map((state) => (
          <Checkbox key={state} label={labels[state]} checked={value.includes(state)} onChange={(on) => onChange(all.filter((one) => (one === state ? on : value.includes(one))))} />
        ))}
      </div>
    </Popover>
  )
}

/** What was sent in the last days, and why something was not. */
export function Deliveries({ destination }: { destination: Destination }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const change = (next: DestinationSearch) => void navigate({ search: { ...search, ...next }, replace: true })
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [isAsking, setAsking] = useState(false)
  const states = statesOf(search.status, DELIVERY_STATES)
  const [text, setText] = useSearchText(search.search, (next) => change({ search: next }))
  const filters: DeliveryFilters = {
    status: states.length > 0 ? states.join(',') : undefined,
    date_from: search.from ?? '-24h',
    date_to: search.to,
    person: search.person,
    search: search.search,
  }
  const queryKey = [...destinationKeys(teamId), destination.id, 'deliveries']
  const list = useInfiniteQuery({
    queryKey: [...queryKey, filters],
    queryFn: ({ pageParam, signal }) => getDeliveries(teamId, destination.id, filters, pageParam, signal),
    initialPageParam: null as number | null,
    getNextPageParam: ({ next }) => next,
  })
  const refresh = () => client.invalidateQueries({ queryKey: destinationKeys(teamId) })
  const retry = useMutation({
    mutationFn: (ids: number[]) => retryDeliveries(teamId, destination.id, { ids }),
    onSuccess: async ({ count }) => {
      setSelected(new Set())
      toast.success(`${plural(count, 'event')} will be sent again`)
      await refresh()
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
  const rows = list.data?.pages.flatMap(({ results }) => results)
  const off = destination.enabled ? undefined : 'Switch the destination on first.'
  // Those that wait are on their way already.
  const again = rows?.filter(({ id, status }) => selected.has(String(id)) && status !== 'pending') ?? []
  const columns: Column<Delivery>[] = [
    { id: 'state', header: 'Status', cell: (row) => <Badge tone={TONES[row.status]}>{LABELS[row.status]}</Badge> },
    { id: 'event', header: 'Event', cell: (row) => <span className="wrap-anywhere">{eventLabel(row.event)}</span> },
    { id: 'person', header: 'Person', belowOnPhone: true, cell: (row) => (row.distinct_id === null ? <span className="text-muted">–</span> : <PersonName person={{ distinctId: row.distinct_id }} />) },
    {
      id: 'details',
      header: 'Answer',
      belowOnPhone: true,
      cell: (row) => <span className="line-clamp-2 wrap-anywhere" title={row.error ?? undefined}>{row.error ?? (row.status_code === null ? '–' : `Status ${row.status_code}`)}</span>,
    },
    { id: 'attempts', header: 'Attempts', align: 'right', belowOnPhone: true, cell: (row) => row.attempts },
    { id: 'first', header: 'First scheduled', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} /> },
    {
      id: 'latest',
      header: 'Latest scheduled',
      belowOnPhone: true,
      cell: (row) => <TimeAgo value={row.status === 'pending' ? row.next_at : (row.finished_at ?? row.next_at)} />,
    },
    { id: 'duration', header: 'Duration', align: 'right', belowOnPhone: true, cell: (row) => (row.duration_ms === null ? '–' : `${formatNumber(row.duration_ms)} ms`) },
  ]
  const isFiltered = states.length > 0 || search.search !== undefined || search.person !== undefined || search.from !== undefined || search.to !== undefined
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <div className="w-full sm:w-72">
          <Input
            type="search"
            aria-label="Search invocations"
            placeholder="Event, error, or an ID"
            value={text}
            onValueChange={setText}
          />
        </div>
        <StatePicker all={DELIVERY_STATES} labels={LABELS} value={states} onChange={(next) => change({ status: next.length === 0 ? undefined : next.join(',') })} />
        <DateRangePicker
          value={{ date_from: search.from ?? '-24h', date_to: search.to ?? null }}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? 'all', to: date_to ?? undefined })}
        />
        {search.person !== undefined && (
          <Button size="sm" onClick={() => change({ person: undefined })} aria-label="Remove the filter for the person">
            Person: <PersonName plain person={{ distinctId: search.person }} /> ✕
          </Button>
        )}
        <span className="flex-1" />
        <Button icon={<RefreshCw size={14} aria-hidden />} loading={list.isRefetching} onClick={() => void list.refetch()}>
          Refresh
        </Button>
        <Button icon={<RotateCw size={14} aria-hidden />} disabledReason={off} onClick={() => setAsking(true)}>
          Re-run…
        </Button>
      </div>
      <OverTime
        id={destination.id}
        range={{ date_from: search.from ?? '-24h', date_to: search.to ?? null }}
        onPick={(from, to) => change({ from, to })}
      />
      <p className="text-muted">Each event is listed for 7 days. The numbers under “Metrics” go back further.</p>
      <BulkBar count={selected.size} onClear={() => setSelected(new Set())}>
        <Button size="sm" loading={retry.isPending} disabledReason={off ?? (again.length === 0 ? 'These are on their way already.' : undefined)} onClick={() => retry.mutate(again.map(({ id }) => id))}>
          Re-run {again.length}
        </Button>
      </BulkBar>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable<Delivery>
          label="Deliveries"
          rows={rows}
          rowKey={(row) => row.id}
          error={list.error}
          onRetry={() => void list.refetch()}
          columns={columns}
          selection={{ selected, onChange: setSelected }}
          expand={(row) => <Details delivery={row} />}
          rowMenu={(row) => [
            {
              label: 'Re-run',
              icon: <RotateCw size={14} aria-hidden />,
              disabledReason: off ?? (row.status === 'pending' ? 'It is on its way already.' : undefined),
              onSelect: () => retry.mutate([row.id]),
            },
            row.distinct_id !== null && { label: 'Only of this person', onSelect: () => change({ person: row.distinct_id ?? undefined }) },
            { label: 'Copy ID', icon: <Copy size={14} aria-hidden />, onSelect: () => void copyText(String(row.id)).then(() => toast.success('Copied')) },
          ]}
          empty={
            isFiltered ? (
              <EmptyState
                title="Nothing matches these filters"
                action={<Button onClick={() => change({ status: undefined, search: undefined, person: undefined, from: undefined, to: undefined })}>Clear filters</Button>}
              />
            ) : (
              <EmptyState title="Nothing in the last 24 hours">Events that match are listed as soon as they arrive.</EmptyState>
            )
          }
          more={{ hasMore: list.hasNextPage, isLoading: list.isFetchingNextPage, error: list.isFetchNextPageError ? list.error : null, load: () => void list.fetchNextPage() }}
        />
      </div>
      <Rerun teamId={teamId} id={destination.id} filters={filters} open={isAsking} onClose={() => setAsking(false)} onDone={() => void refresh()} />
    </div>
  )
}

/** Hours for two days or less, also for the one day that a press on a bar leaves. */
export function unitOf({ date_from: from, date_to: to }: DateRange): 'hour' | 'day' {
  const past = parseRolling(from)
  const isShort = past ? past.unit === 'h' || past.unit === 'M' || (past.unit === 'd' && past.count <= 2) : from === 'dStart' || (from !== null && (from.includes('T') || from === to))
  return isShort ? 'hour' : 'day'
}

/** From the start of one bar to the end of another. The end is part of the time. */
export function spanOf(first: string, last: string, interval: 'hour' | 'day'): [from: string, to: string] {
  const [from, to] = [first.replace(' ', 'T'), last.replace(' ', 'T')]
  return [from, interval === 'day' ? to : new Date(Date.parse(`${to}Z`) + 3_599_000).toISOString().slice(0, 19)]
}

/** A press on a bar leaves only that hour or day in the list, and dragging over several leaves those. */
function OverTime({ id, range, onPick }: { id: string; range: DateRange; onPick: (from: string, to: string) => void }) {
  const { team } = useCurrentProject()
  const interval = unitOf(range)
  const { data } = useQuery(metricsQuery(team.id, id, { ...range, interval }))
  const lines = data && linesOf(data, interval, team.timezone)
  // The list says it when there is nothing.
  if (!lines || lines.every(({ count }) => count === 0)) return null
  return (
    <div className="rounded-lg border border-line bg-surface px-3 py-2">
      <TimeSeriesChart
        title="Invocations over time"
        results={lines}
        interval={interval}
        timezone={team.timezone}
        height={110}
        display="bar"
        stacked
        onPointClick={({ day }) => {
          if (day !== null) onPick(...spanOf(day, day, interval))
        }}
        onZoom={(first, last) => onPick(...spanOf(first, last, interval))}
      />
    </div>
  )
}

function Details({ delivery: { id, event_uuid, event, event_timestamp, next_at, status, attempts, error, status_code } }: { delivery: Delivery }) {
  const facts = [
    ['ID', String(id)],
    ['Event', event],
    ['ID of the event', event_uuid],
    ['Status of the answer', status_code === null ? null : String(status_code)],
  ] as const
  return (
    <div className="flex flex-col gap-2 px-4 py-3">
      <dl className="flex flex-wrap gap-x-6 gap-y-1">
        {facts.map(
          ([label, value]) =>
            value !== null && (
              <div key={label}>
                <dt className="text-xs text-muted">{label}</dt>
                <dd className="font-mono text-xs wrap-anywhere">{value}</dd>
              </div>
            ),
        )}
        <div>
          <dt className="text-xs text-muted">Time of the event</dt>
          <dd>
            <TimeAgo value={event_timestamp} />
          </dd>
        </div>
      </dl>
      {error !== null && <p className="font-mono text-xs whitespace-pre-wrap text-danger wrap-anywhere">{error}</p>}
      {status === 'pending' && attempts > 0 && (
        <p className="text-muted">
          Attempt {attempts + 1}: <TimeAgo value={next_at} />
        </p>
      )}
    </div>
  )
}

/** Sends many again, after it has said how many. Starts with what the list is filtered by. */
function Rerun({ teamId, id, filters, open, onClose, onDone }: { teamId: number; id: string; filters: DeliveryFilters; open: boolean; onClose: () => void; onDone: () => void }) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Re-run invocations" description="These events are sent again, with the settings of now.">
      <RerunForm teamId={teamId} id={id} filters={filters} onClose={onClose} onDone={onDone} />
    </Dialog>
  )
}

/** Those that wait would only be sent twice. */
const OVER = ['sent', 'failed', 'skipped'] as const

function RerunForm({ teamId, id, filters: first, onClose, onDone }: { teamId: number; id: string; filters: DeliveryFilters; onClose: () => void; onDone: () => void }) {
  const start = statesOf(first.status, OVER)
  const [states, setStates] = useState<(typeof OVER)[number][]>(start.length > 0 ? start : ['failed'])
  const [range, setRange] = useState({ date_from: first.date_from ?? null, date_to: first.date_to ?? null })
  const filter: DeliveryFilters = { ...first, status: states.join(','), date_from: range.date_from ?? undefined, date_to: range.date_to ?? undefined }
  const count = useQuery({ ...deliveryCountQuery(teamId, id, filter), enabled: states.length > 0 })
  const run = useMutation({
    mutationFn: () => retryDeliveries(teamId, id, { filter }),
    onSuccess: ({ count: sent }) => {
      toast.success(`${plural(sent, 'event')} will be sent again`)
      onDone()
      onClose()
    },
  })
  const number = states.length === 0 ? 0 : count.data
  return (
    <div className="flex flex-col gap-4">
      <DateRangePicker value={range} onChange={setRange} />
      <div role="group" aria-label="Status" className="flex flex-col gap-2">
        {OVER.map((state) => (
          <Checkbox key={state} label={LABELS[state]} checked={states.includes(state)} onChange={(on) => setStates(OVER.filter((one) => (one === state ? on : states.includes(one))))} />
        ))}
      </div>
      {(first.search !== undefined || first.person !== undefined) && <p className="text-muted">The search and the person of the list count here too.</p>}
      {states.includes('sent') && <Banner tone="warning">With “{LABELS.sent}”, the other service gets the same events a second time.</Banner>}
      <p role="status">{number === undefined ? (count.error ? count.error.message : 'Counting…') : `${plural(number, 'event')} will be sent again.`}</p>
      {run.error && <Banner tone="danger">{run.error.message}</Banner>}
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="primary" loading={run.isPending} disabled={!number} onClick={() => run.mutate()}>
          Re-run {number === undefined ? '' : formatNumber(number)}
        </Button>
      </DialogActions>
    </div>
  )
}
