import { useInfiniteQuery, useQueries } from '@tanstack/react-query'
import { useMemo, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { cx } from '@/lib/cx'
import type { DateRange } from '@/lib/date-range'
import { formatNumber, plural } from '@/lib/format'

import { type TracesFilter, traceStartQuery, tracesQuery } from './api'
import { type Flame, type FlameBox, flameOf, layFlame, typicalOf } from './flame'
import { formatNanos } from './format'
import { describeRange } from './time-range'
import { useTimeZone } from './time-zone'

/** Traces for each of the two times. Each is a request. */
const TRACES = 3
const LEAST_CHANGE = 0.2
const ROW = 24

function useFlame(filter: TracesFilter, service: string, name: string) {
  const teamId = useTeamId()
  const wanted = useMemo<TracesFilter>(
    () => ({
      ...filter,
      serviceNames: [service],
      filterGroup: [...(filter.filterGroup ?? []), { key: 'name', type: 'span', operator: 'exact', value: [name] }],
      flatSpans: true,
    }),
    [filter, service, name],
  )
  const list = useInfiniteQuery(tracesQuery(teamId, wanted))
  // Those of the time before stay in place while others load.
  const spans = list.isPlaceholderData ? undefined : list.data?.pages[0]?.results
  const picked = useMemo(() => typicalOf(spans ?? [], TRACES), [spans])
  return useQueries({
    queries: picked.map(({ trace_id, timestamp }) => traceStartQuery(teamId, trace_id, timestamp)),
    combine: (traces) => {
      const error = list.error ?? traces.find((one) => one.error)?.error ?? null
      const isLoading = !spans || traces.some(({ data }) => !data)
      return {
        error,
        flame: isLoading ? null : flameOf(traces.flatMap(({ data }) => (data ? [data.results] : [])), service, name),
        retry: () => void Promise.all([list.error && list.refetch(), ...traces.map((one) => one.error && one.refetch())]),
      }
    },
  })
}

interface CompareFlamesProps {
  operation: { service: string; name: string }
  filter: TracesFilter
  baseline: DateRange
  onClose: () => void
}

/** What an operation calls and how long that takes, now and before, beside each other. */
export function CompareFlames({ operation: { service, name }, filter, baseline, onClose }: CompareFlamesProps) {
  const [timeZone] = useTimeZone()
  const [focus, setFocus] = useState<string | null>(null)
  const old = useMemo(() => ({ ...filter, dateRange: baseline }), [filter, baseline])
  const now = useFlame(filter, service, name)
  const before = useFlame(old, service, name)
  // Both have the same scale, so that a shorter bar is a faster call.
  const averageOf = (flame: Flame | null) => {
    const call = focus === null ? flame?.calls[0] : flame?.calls.find(({ key }) => key === focus)
    return call && flame ? call.total / flame.samples : 0
  }
  const whole = Math.max(averageOf(now.flame), averageOf(before.flame))
  const title = focus?.split('\n').at(-1)
  return (
    <Dialog open size="xl" onOpenChange={(open) => !open && onClose()} title={`Call tree diff: ${name}`} description={`${service}. Averages of a few traces with a usual duration, from each of the two times.`}>
      <div className="flex flex-col gap-3">
        <div className="flex min-h-7 flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted">
          {focus === null ? (
            <span>Click a call to zoom in.</span>
          ) : (
            <Button size="sm" onClick={() => setFocus(null)}>
              Zoom out of {title}
            </Button>
          )}
          <span className="ml-auto flex flex-wrap gap-x-3">
            {LEGEND.map(([label, className]) => (
              <span key={label} className="flex items-center gap-1">
                <span aria-hidden className={cx('size-3 rounded-xs border border-line', className)} />
                {label}
              </span>
            ))}
          </span>
        </div>
        <div className="grid items-start gap-4 lg:grid-cols-2">
          <Side title="Baseline" when={describeRange(baseline, timeZone)} side={before} other={now.flame} isBaseline whole={whole} focus={focus} onFocus={setFocus} />
          <Side title="Current" when={describeRange(filter.dateRange, timeZone)} side={now} other={before.flame} whole={whole} focus={focus} onFocus={setFocus} />
        </div>
      </div>
    </Dialog>
  )
}

const LEGEND = [
  ['Slower', 'bg-danger-soft'],
  ['Faster', 'bg-success-soft'],
  ['Only in one', 'bg-warning-soft'],
  ['About the same', 'bg-sunken'],
] as const

interface SideProps {
  title: string
  when: string
  side: ReturnType<typeof useFlame>
  other: Flame | null
  isBaseline?: boolean
  whole: number
  focus: string | null
  onFocus: (key: string | null) => void
}

function Side({ title, when, side: { flame, error, retry }, other, isBaseline = false, whole, focus, onFocus }: SideProps) {
  const boxes = useMemo(() => (flame ? layFlame(flame, focus, whole) : []), [flame, focus, whole])
  const others = useMemo(() => new Map(other?.calls.map((call) => [call.key, call.total / other.samples])), [other])
  const rows = boxes.reduce((most, { row }) => Math.max(most, row + 1), 0)
  return (
    <section aria-label={title} className="min-w-0 rounded-lg border border-line bg-surface">
      <h3 className="flex flex-wrap items-baseline gap-x-2 border-b border-line px-3 py-2 font-semibold">
        {title} <span className="text-xs font-normal text-muted">{when}</span>
        {flame && flame.samples > 0 && <span className="ml-auto text-xs font-normal text-muted">{plural(flame.samples, 'span')}</span>}
      </h3>
      {error ? (
        <ErrorState error={error} onRetry={retry} />
      ) : !flame ? (
        <LoadingState />
      ) : boxes.length === 0 ? (
        <EmptyState title={focus === null ? 'No spans at this time' : 'This call was not made at this time'} />
      ) : (
        <div className="overflow-y-auto p-2" style={{ maxHeight: '60dvh' }}>
          <ul aria-label={`Calls, ${title.toLowerCase()}`} className="relative" style={{ height: rows * ROW }}>
            {boxes.map((box) => (
              <Call key={box.call.key} box={box} samples={flame.samples} other={other ? others.get(box.call.key) : box.average} isBaseline={isBaseline} onFocus={onFocus} />
            ))}
          </ul>
        </div>
      )}
    </section>
  )
}

/** Narrower ones cannot be seen or pressed. */
const LEAST_WIDTH = 0.002

function Call({ box: { call, average, row, left, width }, samples, other, isBaseline, onFocus }: { box: FlameBox; samples: number; other: number | undefined; isBaseline: boolean; onFocus: (key: string) => void }) {
  if (width < LEAST_WIDTH) return null
  const [from, to] = isBaseline ? [average, other] : [other, average]
  const change = from === undefined || to === undefined || from === 0 ? null : to / from - 1
  const tone = other === undefined ? 'bg-warning-soft' : change === null || Math.abs(change) < LEAST_CHANGE ? 'bg-sunken' : change > 0 ? 'bg-danger-soft' : 'bg-success-soft'
  const said = other === undefined ? (isBaseline ? 'gone' : 'new') : change === null || Math.abs(change) < 0.01 ? '' : `${change > 0 ? '+' : ''}${(change * 100).toFixed(0)}%`
  const calls = call.count / samples
  const facts = [
    `${call.name} · ${call.service}`,
    `${formatNanos(Math.round(average))}${said && ` (${said})`}`,
    `${formatNumber(Math.round(calls * 10) / 10)} ${calls === 1 ? 'call' : 'calls'}`,
    call.errors > 0 && plural(call.errors, 'error'),
  ].filter(Boolean)
  const shown = said || formatNanos(Math.round(average))
  return (
    <li className="absolute" style={{ top: row * ROW, left: `${left * 100}%`, width: `${width * 100}%`, height: ROW - 2 }}>
      <button
        type="button"
        title={facts.join('\n')}
        // What can be seen comes first, so that it can be said to voice control.
        aria-label={[`${call.name} ${shown}`, ...facts.slice(1), call.service].join(', ')}
        onClick={() => onFocus(call.key)}
        className={cx('flex size-full items-center gap-1 overflow-hidden rounded-xs border border-line px-1 text-left text-xs whitespace-nowrap hover:border-accent', tone, call.errors > 0 && 'text-danger')}
      >
        <span className="truncate font-medium">{call.name}</span>{' '}
        <span className="ml-auto text-muted tabular-nums">{shown}</span>
      </button>
    </li>
  )
}
