import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import type { Tone } from '@/components/banner'
import { Button } from '@/components/button'
import { EmptyState, ErrorState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { cx } from '@/lib/cx'
import type { DateRange } from '@/lib/date-range'
import { formatNumber } from '@/lib/format'

import { toSearch } from './actions'
import { type Operation, operationsQuery, type TracesFilter } from './api'
import { CompareFlames } from './compare-flames'
import { Segmented } from './controls'
import { formatNanos } from './format'

export const formatRate = (count: number, seconds: number) => {
  const rate = count / seconds
  if (rate >= 1) return `${rate.toFixed(rate < 10 ? 1 : 0)}/s`
  return rate * 60 >= 1 ? `${(rate * 60).toFixed(1)}/min` : `${(rate * 3600).toFixed(1)}/h`
}
export const formatShare = (part: number, all: number) => `${all === 0 ? 0 : ((part / all) * 100).toFixed(part === 0 ? 0 : 1)}%`

const keyOf = ({ service_name, name }: Operation) => `${service_name}\n${name}`

function Name({ operation: { service_name, name }, dateRange }: { operation: Operation; dateRange: DateRange }) {
  const teamId = useTeamId()
  return (
    <Link
      to="/project/$teamId/traces/operation"
      params={{ teamId }}
      search={{ service: service_name, name, ...toSearch(dateRange) }}
      title={name}
      className="font-medium text-accent hover:underline"
    >
      {name}
    </Link>
  )
}

/** What each service does, with how often, how long and how well. */
export function Operations({ filter }: { filter: TracesFilter }) {
  const found = useQuery(operationsQuery(useTeamId(), filter))
  const seconds = found.data?.seconds ?? 1
  const duration = (id: string, header: string, value: (one: Operation) => number): Column<Operation> => ({
    id,
    header,
    align: 'right',
    width: '6.5rem',
    sortValue: value,
    cell: (one) => formatNanos(Math.round(value(one))),
  })
  const columns: Column<Operation>[] = [
    { id: 'service', header: 'Service', width: '12.5rem', sortValue: (one) => one.service_name, cell: (one) => one.service_name },
    { id: 'name', header: 'Operation', width: '20rem', sortValue: (one) => one.name, cell: (one) => <Name operation={one} dateRange={filter.dateRange} /> },
    {
      id: 'requests',
      header: 'Requests',
      align: 'right',
      width: '9rem',
      sortValue: (one) => one.count,
      cell: (one) => (
        <>
          {formatRate(one.count, seconds)} <span className="text-xs text-muted">{formatNumber(one.count)}</span>
        </>
      ),
    },
    {
      id: 'rate',
      header: 'Error rate',
      align: 'right',
      width: '6.5rem',
      sortValue: (one) => one.error_count / one.count,
      cell: (one) => <span className={cx(one.error_count > 0 && 'text-danger')}>{formatShare(one.error_count, one.count)}</span>,
    },
    { id: 'errors', header: 'Errors', align: 'right', width: '6rem', sortValue: (one) => one.error_count, cell: (one) => formatNumber(one.error_count) },
    duration('p50', 'p50', (one) => one.p50_duration_nano),
    duration('p95', 'p95', (one) => one.p95_duration_nano),
    duration('p99', 'p99', (one) => one.p99_duration_nano),
    duration('p999', 'p99.9', (one) => one.p999_duration_nano),
    duration('total', 'Total time', (one) => one.total_duration_nano),
  ]
  return (
    <div className="flex min-h-0 flex-1 flex-col max-md:h-[70dvh]">
      <div className={cx('min-h-0 flex-1', found.isPlaceholderData && 'opacity-60')}>
        <DataTable
          label="Operations"
          columns={columns}
          rows={found.data?.results}
          rowKey={keyOf}
          defaultSort={{ column: 'total', descending: true }}
          height="100%"
          error={found.error}
          onRetry={() => void found.refetch()}
          empty={<EmptyState title="No operations found">Choose a longer time or fewer filters.</EmptyState>}
        />
      </div>
      {found.data?.hasMore && <p className="px-3 py-2 text-xs text-muted">The 1,000 with the most time. Use filters to see others.</p>}
    </div>
  )
}

export type Verdict = 'regressed' | 'improved' | 'new' | 'gone' | 'same'
export interface Compared {
  key: string
  now: Operation | null
  before: Operation | null
  verdict: Verdict
  /** Change of p95, as a part of that before. */
  change: number | null
}
/** With fewer, a percentile says little. */
const LEAST_SAMPLES = 10
const LEAST_CHANGE = 0.2

/** Puts the operations of two times next to each other. */
export function compareOperations(now: readonly Operation[], before: readonly Operation[]): Compared[] {
  const old = new Map(before.map((one) => [keyOf(one), one]))
  const rows = now.map((one): Compared => {
    const other = old.get(keyOf(one)) ?? null
    old.delete(keyOf(one))
    if (other === null) return { key: keyOf(one), now: one, before: null, verdict: 'new', change: null }
    const change = other.p95_duration_nano === 0 ? null : one.p95_duration_nano / other.p95_duration_nano - 1
    const isSure = Math.min(one.count, other.count) >= LEAST_SAMPLES && change !== null
    const verdict = !isSure || Math.abs(change) < LEAST_CHANGE ? 'same' : change > 0 ? 'regressed' : 'improved'
    return { key: keyOf(one), now: one, before: other, verdict, change }
  })
  return [...rows, ...[...old].map(([key, one]): Compared => ({ key, now: null, before: one, verdict: 'gone', change: null }))]
}

/** New ones first, then by the size of the change, and what has gone at the end. */
function rankOf({ verdict, change, now }: Compared): number {
  if (verdict === 'gone') return -2
  if (verdict === 'new') return (now?.count ?? 0) >= LEAST_SAMPLES ? 1e12 : -1
  return Math.abs(change ?? 0)
}

const VERDICTS: { value: Verdict | 'all'; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'regressed', label: 'Regressed' },
  { value: 'improved', label: 'Improved' },
  { value: 'new', label: 'New' },
  { value: 'gone', label: 'Gone' },
]
const TONES: Partial<Record<Verdict, Tone>> = { regressed: 'danger', improved: 'success', new: 'info' }

/** The value now, with its change against before. More is worse, unless it is only a count. */
function Delta({ row, value, format, isNeutral = false }: { row: Compared; value: (one: Operation) => number; format: (value: number) => string; isNeutral?: boolean }) {
  const { now, before } = row
  const shown = now ?? before
  if (!shown) return null
  const isSure = now && before && Math.min(now.count, before.count) >= LEAST_SAMPLES
  const change = now && before && value(before) > 0 ? value(now) / value(before) - 1 : null
  const isColoured = !isNeutral && isSure && change !== null && Math.abs(change) >= 0.01
  return (
    <span className={cx(now === null && 'opacity-60')}>
      {format(value(shown))}
      {change !== null && (
        <span className={cx('ml-1.5 text-xs', isColoured ? (change > 0 ? 'text-danger' : 'text-success') : 'text-muted')}>
          {change > 0 ? '+' : ''}
          {(change * 100).toFixed(0)}%
        </span>
      )}
    </span>
  )
}

export function OperationsCompare({ filter, baseline }: { filter: TracesFilter; baseline: DateRange }) {
  const teamId = useTeamId()
  const now = useQuery(operationsQuery(teamId, filter))
  const before = useQuery(operationsQuery(teamId, { ...filter, dateRange: baseline }))
  const [shown, setShown] = useState<Verdict | 'all'>('all')
  const [opened, setOpened] = useState<{ service: string; name: string } | null>(null)
  const [sort, setSort] = useState<Sort | undefined>({ column: 'change', descending: true })
  const error = now.error ?? before.error
  const all = now.data && before.data && compareOperations(now.data.results, before.data.results)
  const rows = all?.filter(({ verdict }) => shown === 'all' || verdict === shown)
  const nanos = (value: number) => formatNanos(Math.round(value))
  const of = (row: Compared) => row.now ?? row.before!
  const columns: Column<Compared>[] = [
    { id: 'service', header: 'Service', width: '12.5rem', sortValue: (row) => of(row).service_name, cell: (row) => of(row).service_name },
    {
      id: 'name',
      header: 'Span name',
      width: '24rem',
      sortValue: (row) => of(row).name,
      cell: (row) => {
        const tone = TONES[row.verdict]
        return (
          <span className={cx('flex min-w-0 items-center gap-1.5', row.verdict === 'gone' && 'opacity-60')}>
            {row.verdict !== 'same' && <Badge {...(tone && { tone })}>{VERDICTS.find(({ value }) => value === row.verdict)?.label}</Badge>}
            <span className="truncate">
              <Name operation={of(row)} dateRange={row.now ? filter.dateRange : baseline} />
            </span>
          </span>
        )
      },
    },
    {
      id: 'count',
      header: 'Count',
      align: 'right',
      width: '9rem',
      sortValue: (row) => of(row).count,
      cell: (row) => <Delta row={row} isNeutral value={(one) => one.count} format={formatNumber} />,
    },
    {
      id: 'p50',
      header: 'p50',
      align: 'right',
      width: '9rem',
      sortValue: (row) => of(row).p50_duration_nano,
      cell: (row) => <Delta row={row} value={(one) => one.p50_duration_nano} format={nanos} />,
    },
    {
      id: 'p95',
      header: 'p95',
      align: 'right',
      width: '9rem',
      sortValue: (row) => of(row).p95_duration_nano,
      cell: (row) => <Delta row={row} value={(one) => one.p95_duration_nano} format={nanos} />,
    },
    {
      id: 'errors',
      header: 'Errors',
      align: 'right',
      width: '9rem',
      sortValue: (row) => of(row).error_count,
      cell: (row) => <Delta row={row} value={(one) => one.error_count} format={formatNumber} />,
    },
  ]
  if (error) return <ErrorState error={error} onRetry={() => void Promise.all([now.refetch(), before.refetch()])} />
  // This order has no column of its own.
  const sorted = sort?.column === 'change' && rows ? rows.toSorted((a, b) => rankOf(b) - rankOf(a)) : rows
  return (
    <div className="flex min-h-0 flex-1 flex-col max-md:h-[70dvh]">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-2 py-1.5">
        <div className="max-w-full overflow-x-auto">
          <Segmented
            label="Change"
            options={VERDICTS.map(({ value, label }) => ({
              value,
              label: `${label} (${value === 'all' ? (all?.length ?? 0) : (all?.filter(({ verdict }) => verdict === value).length ?? 0)})`,
            }))}
            value={shown}
            onChange={setShown}
          />
        </div>
        {sort?.column !== 'change' && (
          <Button size="sm" onClick={() => setSort({ column: 'change', descending: true })}>
            Sort by biggest change
          </Button>
        )}
      </div>
      <div className={cx('min-h-0 flex-1', (now.isPlaceholderData || before.isPlaceholderData) && 'opacity-60')}>
        <DataTable
          // The order by change is made here, the others by the table.
          key={sort?.column === 'change' ? 'change' : 'column'}
          label="Operations compared"
          columns={columns}
          rows={sort?.column === 'change' ? sorted : sortBy(rows, columns, sort)}
          rowKey={({ key }) => key}
          onRowClick={(row) => setOpened({ service: of(row).service_name, name: of(row).name })}
          sort={sort}
          onSortChange={setSort}
          height="100%"
          empty={<EmptyState title="No operations found">None changed like this between the two times.</EmptyState>}
        />
      </div>
      {opened && <CompareFlames operation={opened} filter={filter} baseline={baseline} onClose={() => setOpened(null)} />}
    </div>
  )
}

function sortBy(rows: Compared[] | undefined, columns: readonly Column<Compared>[], sort: Sort | undefined) {
  const value = columns.find(({ id }) => id === sort?.column)?.sortValue
  if (!rows || !value) return rows
  return rows.toSorted((left, right) => {
    const [a, b] = [value(left) ?? 0, value(right) ?? 0]
    const order = typeof a === 'number' && typeof b === 'number' ? a - b : String(a).localeCompare(String(b))
    return sort?.descending ? -order : order
  })
}
