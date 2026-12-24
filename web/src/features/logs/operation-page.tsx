import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ChevronLeft, ChevronRight, RefreshCw } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'

import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState, Skeleton } from '@/components/states'
import { formatNumber } from '@/lib/format'

import { toSearch } from './actions'
import { durationsQuery, heatmapQuery, operationsQuery, type TracesFilter, tracesQuery } from './api'
import type { AttributeActions } from './attributes'
import { Segmented } from './controls'
import { formatBucket, formatLogTime, formatNanos } from './format'
import { durationFilters, type Durations, LatencyHeatmap, LatencyHistogram } from './latency'
import { columnOf } from './logs-viewer'
import { formatRate, formatShare } from './operations'
import { type OperationSearch, rangeOf } from './search'
import { useSpanColumns } from './span-columns'
import { TimeRangePicker } from './time-range-picker'
import { useTimeZone } from './time-zone'
import { TraceFacts, TraceView, useTrace } from './trace-view'
import { ChartState } from './volume-chart'

const route = getRouteApi('/signed-in/project/$teamId/traces/operation')
const CHARTS = [
  { value: 'histogram', label: 'Histogram' },
  { value: 'heatmap', label: 'Heatmap' },
] as const

/** One operation of a service: how long it takes, and examples of its traces to step through. */
export function OperationPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const [timeZone] = useTimeZone()
  const { service, name, from, to, min, max } = search
  const change = (next: Partial<OperationSearch>) => void navigate({ search: { ...search, ...next }, replace: true })
  const chosen = useMemo<Durations | null>(() => {
    const durations = { min: Number(min ?? 0), max: Number(max ?? NaN) }
    return Number.isFinite(durations.min) && Number.isFinite(durations.max) ? durations : null
  }, [min, max])
  const filter = useMemo<TracesFilter>(
    () => ({
      dateRange: rangeOf({ from, to }),
      ...(service !== undefined && { serviceNames: [service] }),
      filterGroup: [{ key: 'name', type: 'span', operator: 'exact', value: [name ?? ''] }],
      rootSpans: false,
    }),
    [service, name, from, to],
  )
  const { dateRange } = filter
  const isKnown = name !== undefined
  const isHeatmap = search.chart === 'heatmap'
  const stats = useQuery({ ...operationsQuery(teamId, filter), enabled: isKnown })
  const durations = useQuery({ ...durationsQuery(teamId, filter), enabled: isKnown && !isHeatmap })
  const heatmap = useQuery({ ...heatmapQuery(teamId, filter), enabled: isKnown && isHeatmap })
  const { rootSpans: _, ...shared } = filter
  const samples = useInfiniteQuery({
    ...tracesQuery(teamId, {
      ...shared,
      flatSpans: true,
      ...(chosen && { filterGroup: [...(filter.filterGroup ?? []), ...durationFilters(chosen)] }),
    }),
    enabled: isKnown,
  })
  const one = stats.data?.results[0]
  const back = (
    <BackLink to="/project/$teamId/traces" memoryKey="traces">
      Tracing
    </BackLink>
  )
  if (!isKnown) {
    return (
      <>
        <SceneHeader name="Operation" back={back} />
        <EmptyState
          title="No operation chosen"
          action={
            <LinkButton to="/project/$teamId/traces" params={{ teamId }} search={{ show: 'operations' }}>
              All operations
            </LinkButton>
          }
        >
          Open one from the list of operations.
        </EmptyState>
      </>
    )
  }
  const figure = (value: number | undefined) => (value === undefined ? undefined : formatNanos(Math.round(value)))
  return (
    <>
      <SceneHeader
        name={name}
        back={back}
        {...(service !== undefined && { description: service })}
        actions={
          <>
            <TimeRangePicker value={dateRange} onChange={(range) => change(toSearch(range))} />
            <IconButton
              variant="secondary"
              label="Refresh"
              loading={stats.isFetching}
              icon={<RefreshCw size={16} aria-hidden />}
              onClick={() => void queryClient.invalidateQueries({ queryKey: ['traces', teamId] })}
            />
          </>
        }
      />
      <div className="flex flex-col gap-4">
        {stats.error && !stats.data ? (
          <ErrorState error={stats.error} onRetry={() => void stats.refetch()} />
        ) : (
          <dl className="grid grid-cols-2 gap-2 sm:grid-cols-5">
            <Figure name="Requests" isLoading={!stats.data}>
              {one && stats.data ? `${formatRate(one.count, stats.data.seconds)}` : '0'}
              {one && <span className="ml-1.5 text-xs font-normal text-muted">{formatNumber(one.count)}</span>}
            </Figure>
            <Figure name="Error rate" isLoading={!stats.data}>
              <span className={one?.error_count ? 'text-danger' : undefined}>{one ? formatShare(one.error_count, one.count) : '–'}</span>
            </Figure>
            <Figure name="p50" isLoading={!stats.data}>
              {figure(one?.p50_duration_nano) ?? '–'}
            </Figure>
            <Figure name="p95" isLoading={!stats.data}>
              {figure(one?.p95_duration_nano) ?? '–'}
            </Figure>
            <Figure name="p99" isLoading={!stats.data}>
              {figure(one?.p99_duration_nano) ?? '–'}
            </Figure>
          </dl>
        )}
        <Panel
          title="Latency distribution"
          description={isHeatmap ? 'Drag to select a time and a duration range.' : 'Drag to select a duration range.'}
          actions={
            <span className="flex items-center gap-2">
              {chosen && (
                <>
                  <span className="text-xs text-muted">
                    {formatBucket(chosen.min)} – {formatBucket(chosen.max)}
                  </span>
                  <Button size="sm" onClick={() => change({ min: undefined, max: undefined })}>
                    Clear
                  </Button>
                </>
              )}
              <Segmented
                label="Chart"
                options={CHARTS}
                value={search.chart ?? 'histogram'}
                onChange={(chart) => change({ chart: chart === 'heatmap' ? chart : undefined })}
              />
            </span>
          }
        >
          {isHeatmap ? (
            <ChartState error={heatmap.data ? null : heatmap.error} isLoading={!heatmap.data} isEmpty={heatmap.data?.results.length === 0} onRetry={() => void heatmap.refetch()}>
              {heatmap.data && (
                <LatencyHeatmap
                  data={heatmap.data}
                  timeZone={timeZone}
                  loading={heatmap.isPlaceholderData}
                  onSelect={(range, picked) => change({ ...toSearch(range), min: String(picked.min), max: String(picked.max) })}
                />
              )}
            </ChartState>
          ) : (
            <ChartState error={durations.data ? null : durations.error} isLoading={!durations.data} isEmpty={durations.data?.results.length === 0} onRetry={() => void durations.refetch()}>
              <LatencyHistogram
                results={durations.data?.results ?? []}
                chosen={chosen}
                loading={durations.isPlaceholderData}
                onSelect={(picked) => change({ min: String(picked.min), max: String(picked.max) })}
              />
            </ChartState>
          )}
        </Panel>
        {samples.error && !samples.data ? (
          <ErrorState error={samples.error} onRetry={() => void samples.refetch()} />
        ) : !samples.data ? (
          <LoadingState />
        ) : (
          <Samples
            // Other spans begin at the first one again.
            key={JSON.stringify([filter, chosen])}
            spans={samples.data.pages.flatMap(({ results }) => results)}
            hasMore={samples.hasNextPage}
            isLoading={samples.isFetchingNextPage}
            onMore={() => void samples.fetchNextPage()}
            dateRange={dateRange}
            timeZone={timeZone}
          />
        )}
      </div>
    </>
  )
}

function Figure({ name, isLoading, children }: { name: string; isLoading: boolean; children: ReactNode }) {
  return (
    <div className="rounded-lg border border-line bg-surface px-3 py-2">
      <dt className="text-xs text-muted">{name}</dt>
      <dd className="text-base font-semibold tabular-nums">{isLoading ? <Skeleton className="h-6 w-16" /> : children}</dd>
    </div>
  )
}

type Sample = { trace_id: string; span_id: string; timestamp: string; duration_nano: number }

function Samples({
  spans,
  hasMore,
  isLoading,
  onMore,
  dateRange,
  timeZone,
}: {
  spans: readonly Sample[]
  hasMore: boolean
  isLoading: boolean
  onMore: () => void
  dateRange: TracesFilter['dateRange']
  timeZone: string
}) {
  const teamId = useTeamId()
  const navigate = route.useNavigate()
  const [at, setAt] = useState(0)
  const [selected, setSelected] = useState<string | null>(null)
  const [columns, setColumns] = useSpanColumns()
  const sample = spans[at]
  const trace = useTrace(sample?.trace_id ?? '', sample?.timestamp ?? null)
  if (!sample) return <EmptyState title="No samples">No span of this operation fits in this time.</EmptyState>
  const go = (to: number) => {
    setAt(to)
    setSelected(null)
    if (to >= spans.length - 2 && hasMore && !isLoading) onMore()
  }
  const actions: AttributeActions = {
    product: 'traces',
    dateRange,
    onFilter: (filter) => void navigate({ to: '/project/$teamId/traces', params: { teamId }, search: { ...toSearch(dateRange), filters: [filter] } }),
    hasColumn: (type, key) => columns.some(({ id }) => id === columnOf(type, key)),
    onColumn: (type, key) => {
      const id = columnOf(type, key)
      setColumns(columns.some((column) => column.id === id) ? columns.filter((column) => column.id !== id) : [...columns, { id }])
    },
  }
  return (
    <Panel
      title="Samples"
      description={<span className="tabular-nums">{`${formatLogTime(sample.timestamp, timeZone)} · ${formatNanos(sample.duration_nano)}`}</span>}
      actions={
        <span className="flex items-center gap-1">
          <IconButton size="sm" label="Previous sample" disabled={at === 0} icon={<ChevronLeft size={14} aria-hidden />} onClick={() => go(at - 1)} />
          <span role="status" className="text-xs tabular-nums">
            {at + 1} of {formatNumber(spans.length)}
            {hasMore && '+'}
          </span>
          <IconButton size="sm" label="Next sample" disabled={at >= spans.length - 1} icon={<ChevronRight size={14} aria-hidden />} onClick={() => go(at + 1)} />
          <LinkButton
            size="sm"
            to="/project/$teamId/traces"
            params={{ teamId }}
            search={{ ...toSearch(dateRange), trace: sample.trace_id, span: sample.span_id, ts: sample.timestamp }}
          >
            Open trace
          </LinkButton>
        </span>
      }
    >
      <TraceFacts traceId={sample.trace_id} trace={trace} />
      <div className="mt-3 flex md:h-[36rem]">
        <TraceView
          key={sample.trace_id}
          trace={trace}
          selected={selected ?? sample.span_id}
          onSelect={({ span_id }) => setSelected(span_id)}
          actions={actions}
        />
      </div>
    </Panel>
  )
}
