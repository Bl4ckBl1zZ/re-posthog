import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate, useRouter } from '@tanstack/react-router'
import { Link2, RefreshCw, SquareArrowOutUpRight, Waypoints } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { cx } from '@/lib/cx'
import type { DateRange } from '@/lib/date-range'
import { formatNumber } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'

import { copy, toSearch } from './actions'
import {
  durationsQuery,
  hasSpansQuery,
  heatmapQuery,
  type SavedView,
  type Span,
  spanCountQuery,
  spanServicesQuery,
  traceBarsQuery,
  type TracesFilter,
  tracesQuery,
  viewsQuery,
} from './api'
import type { AttributeActions } from './attributes'
import { CompareBar, CompareMenu } from './compare'
import { Segmented } from './controls'
import { ColumnsButton, DisplayBar } from './display-bar'
import { Drawer } from './drawer'
import { withFilter } from './filter-list'
import { AddFilter, Chip, ChipRow, FilterChips } from './filters'
import { Install } from './install'
import { durationFilters, type Durations, LatencyHeatmap, LatencyHistogram } from './latency'
import { columnOf } from './logs-viewer'
import { Operations, OperationsCompare } from './operations'
import { SearchBox } from './query-bar'
import { readTracesSearch, toTracesFilter, type TracesSearch } from './search'
import { SpanColumnsDialog } from './span-columns-dialog'
import { fromSpanViewColumns, isAttribute, toSpanViewColumns, useSpanColumns } from './span-columns'
import { SpanList } from './span-list'
import { summarize } from './summary'
import { earlier, zoom } from './time-range'
import { TimeRangePicker } from './time-range-picker'
import { useTimeZone } from './time-zone'
import { TraceFacts, TraceView, useTrace } from './trace-view'
import { fromTracesView, toTracesView } from './views'
import { SavedViews } from './views-menu'
import { ChartSection, ChartState, VolumeChart } from './volume-chart'

const route = getRouteApi('/signed-in/project/$teamId/traces')
const STATUS = ['ok', 'error'] as const
const MODES = [
  { value: 'spans', label: 'Spans' },
  { value: 'traces', label: 'Traces' },
  { value: 'operations', label: 'Operations' },
] as const
const CHARTS = [
  { value: 'activity', label: 'Activity' },
  { value: 'heatmap', label: 'Heatmap' },
] as const
const orNone = <Item,>(items: Item[]) => (items.length > 0 ? items : undefined)
const onlyThis = (search: TracesSearch): TracesSearch => ({ ...readTracesSearch({}), ...search })
const isLinkToView = ({ saved, lost: _, ...rest }: TracesSearch) => saved !== undefined && Object.values(rest).every((value) => value === undefined)

export function TracesPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const router = useRouter()
  const queryClient = useQueryClient()
  const [timeZone] = useTimeZone()
  const [columns, setColumns] = useSpanColumns()
  const [seen, setSeen] = useState<{ from: number; to: number } | null>(null)
  const [isChoosing, setChoosing] = useState(false)
  const change = (next: Partial<TracesSearch>) => void navigate({ search: { ...search, ...next }, replace: true })

  // The page of an operation leads back to the list as it was.
  useListMemory({
    key: 'traces',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['from', 'to', 'q', 'services', 'filters', 'session', 'person', 'errors', 'show', 'chart', 'order', 'ascending', 'saved'],
  })

  const mode = search.show ?? 'spans'
  const isAscending = search.ascending === true
  const filters = search.filters ?? []
  // What is open over the list changes nothing in it.
  const { from, to, q, services, errors, session, person } = search
  const base = useMemo<TracesFilter>(
    () => toTracesFilter({ from, to, q, services, filters: search.filters, errors, session, person }),
    [from, to, q, services, search.filters, errors, session, person],
  )
  const { dateRange } = base
  const isFiltered = Object.keys(base).length > 1
  // Of all spans. For traces only of the first ones, unless a filter asks for what can be inside.
  const all: TracesFilter = mode === 'traces' && !isFiltered ? base : { ...base, rootSpans: false }
  const hasAttributes = columns.some(({ id }) => isAttribute(id))
  const list = useInfiniteQuery({
    ...tracesQuery(
      teamId,
      {
        ...(mode === 'traces' ? all : { ...base, flatSpans: true }),
        orderBy: search.order ?? 'timestamp',
        orderDirection: isAscending ? 'ASC' : 'DESC',
      },
      hasAttributes,
    ),
    enabled: mode !== 'operations' && search.compare === undefined,
  })
  const isDistribution = search.order === 'duration' && search.chart === undefined
  const count = useQuery(spanCountQuery(teamId, all))
  const bars = useQuery({ ...traceBarsQuery(teamId, all), enabled: search.chart === undefined && !isDistribution })
  const heatmap = useQuery({ ...heatmapQuery(teamId, all), enabled: search.chart === 'heatmap' })
  const durations = useQuery({ ...durationsQuery(teamId, all), enabled: isDistribution })
  const names = useQuery(spanServicesQuery(teamId, dateRange))
  const any = useQuery(hasSpansQuery(teamId))
  const views = useQuery({ ...viewsQuery(teamId, 'traces'), enabled: search.saved !== undefined })
  const view = views.data?.results.find(({ short_id }) => short_id === search.saved)
  const spans = useMemo(() => list.data?.pages.flatMap(({ results }) => results) ?? [], [list.data])

  const openView = (one: SavedView, replace = false) => {
    const known = fromTracesView(one.filters)
    if (known === null) return change({ saved: undefined, lost: true })
    const own = fromSpanViewColumns(one.columns)
    if (own !== null) setColumns(own)
    void navigate({ search: onlyThis({ ...known, saved: one.short_id }), replace })
  }
  const isWaiting = isLinkToView(search)
  useEffect(() => {
    if (isWaiting && view) openView(view, true)
    // Once for each link.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isWaiting, view])

  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list
  const onEnd = useCallback(() => {
    if (hasNextPage && !isFetchingNextPage && !isFetchNextPageError) void fetchNextPage()
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage])

  const setRange = (range: DateRange) => change(toSearch(range))
  /** Instead of the ones that were there. */
  const withDurations = (chosen: Durations) => [...filters.filter(({ key, type }) => key !== 'duration_nano' || type !== 'span'), ...durationFilters(chosen)]
  const refresh = () => void queryClient.invalidateQueries({ queryKey: ['traces', teamId] })
  const actions: AttributeActions = {
    product: 'traces',
    dateRange,
    onFilter: (added) => change({ filters: withFilter(filters, added) }),
    hasColumn: (type, key) => columns.some(({ id }) => id === columnOf(type, key)),
    onColumn: (type, key) => {
      const id = columnOf(type, key)
      setColumns(columns.some((column) => column.id === id) ? columns.filter((column) => column.id !== id) : [...columns, { id }])
    },
  }
  const toTrace = (span: Span) => ({ trace: span.trace_id, span: mode === 'traces' ? undefined : span.span_id, ts: span.timestamp })
  const linkOf = (one: Pick<TracesSearch, 'trace' | 'span' | 'ts'>) =>
    new URL(router.buildLocation({ to: '/project/$teamId/traces', params: { teamId }, search: one }).href, window.location.origin).href

  const header = (
    <SceneHeader name={view?.name ?? 'Tracing'} description="What each request did and how long it took, sent with OpenTelemetry." />
  )
  if (any.data?.hasSpans === false && search.trace === undefined) {
    return (
      <>
        {header}
        <Install product="traces" />
      </>
    )
  }
  const baseline = search.compare && earlier(dateRange, search.compare, Math.floor(Date.now() / 60_000) * 60_000)
  const total = count.data && (mode === 'traces' ? count.data.traceCount : count.data.count)
  const thing = mode === 'traces' ? 'trace' : 'span'
  const hasChips = !!(services?.length || filters.length > 0 || session || person || errors)
  return (
    <div className="flex flex-col md:h-[calc(100dvh-2.5rem)] md:min-h-150">
      {header}
      <div className="flex min-h-0 flex-1 flex-col gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-full sm:w-52">
            <MultiCombobox
              aria-label="Services"
              placeholder="All services"
              options={(names.data?.results ?? []).map(({ name }) => ({ value: name, label: name }))}
              values={services ?? []}
              onChange={(values) => change({ services: orNone(values) })}
              allowCustom
            />
          </div>
          <div className="min-w-50 flex-1 sm:max-w-75">
            <SearchBox label="Search spans" placeholder="Search by name or trace ID…" value={q ?? ''} onChange={(next) => change({ q: next || undefined })} />
          </div>
          <AddFilter product="traces" dateRange={dateRange} filters={filters} onChange={(next) => change({ filters: orNone(next) })} />
          <Button aria-pressed={errors === true} onClick={() => change({ errors: errors ? undefined : true })}>
            With errors
          </Button>
          <span className="ml-auto flex flex-wrap items-center gap-1">
            <TimeRangePicker value={dateRange} onChange={setRange} />
            <IconButton
              variant="secondary"
              label="Refresh"
              loading={list.isFetching && !isFetchingNextPage}
              icon={<RefreshCw size={16} aria-hidden />}
              onClick={refresh}
            />
            <SavedViews
              product="traces"
              current={{ filters: toTracesView(search), columns: toSpanViewColumns(columns), summary: summarize(search, timeZone) }}
              summarize={(one) => {
                const known = fromTracesView(one.filters)
                return known && summarize(known, timeZone)
              }}
              onOpen={openView}
            />
          </span>
        </div>
        <ChipRow isEmpty={!hasChips}>
          {!!services?.length && (
            <Chip name="service" onRemove={() => change({ services: undefined })}>
              <span className="truncate px-1.5">Service is {services.join(', ')}</span>
            </Chip>
          )}
          {errors && (
            <Chip name="errors" onRemove={() => change({ errors: undefined })}>
              <span className="px-1.5">Status is Error</span>
            </Chip>
          )}
          <FilterChips product="traces" dateRange={dateRange} filters={filters} onChange={(next) => change({ filters: orNone(next) })} />
          {session && (
            <Chip name={`session ${session}`} onRemove={() => change({ session: undefined })}>
              <span className="truncate px-1.5">Session {session}</span>
            </Chip>
          )}
          {person && (
            <Chip name={`person ${person}`} onRemove={() => change({ person: undefined })}>
              <span className="truncate px-1.5">Person {person}</span>
            </Chip>
          )}
        </ChipRow>
        {search.lost && (
          <Banner tone="warning">
            This address had filters where one of several is enough. They cannot be shown here and were left out.{' '}
            <Button size="sm" onClick={() => change({ lost: undefined })}>
              OK
            </Button>
          </Banner>
        )}
        <ChartSection
          name="traces-chart"
          title={search.chart === 'heatmap' ? 'Latency heatmap' : isDistribution ? 'Duration distribution' : 'Volume over time'}
          actions={
            <Segmented
              label="Chart"
              options={CHARTS}
              value={search.chart ?? 'activity'}
              onChange={(chart) => change({ chart: chart === 'heatmap' ? chart : undefined })}
            />
          }
        >
          {search.chart === 'heatmap' ? (
            <ChartState error={heatmap.data ? null : heatmap.error} isLoading={!heatmap.data} isEmpty={heatmap.data?.results.length === 0} onRetry={() => void heatmap.refetch()}>
              {heatmap.data && (
                <LatencyHeatmap
                  data={heatmap.data}
                  timeZone={timeZone}
                  loading={heatmap.isPlaceholderData}
                  onSelect={(range, chosen) => change({ ...toSearch(range), filters: withDurations(chosen) })}
                />
              )}
            </ChartState>
          ) : isDistribution ? (
            <ChartState error={durations.data ? null : durations.error} isLoading={!durations.data} isEmpty={durations.data?.results.length === 0} onRetry={() => void durations.refetch()}>
              <LatencyHistogram
                results={durations.data?.results ?? []}
                chosen={null}
                loading={durations.isPlaceholderData}
                onSelect={(chosen) => change({ filters: withDurations(chosen) })}
              />
            </ChartState>
          ) : (
            <ChartState error={bars.data ? null : bars.error} isLoading={!bars.data} isEmpty={bars.data?.results.every((bar) => bar.count === 0) ?? false} onRetry={() => void bars.refetch()}>
              <VolumeChart
                label={mode === 'traces' ? 'Traces over time' : 'Spans over time'}
                bars={bars.data?.results ?? []}
                by="status"
                order={STATUS}
                timeZone={timeZone}
                loading={bars.isPlaceholderData}
                onZoom={setRange}
                visible={mode === 'operations' || baseline ? null : seen}
              />
            </ChartState>
          )}
        </ChartSection>
        <section aria-label="Results" className="flex min-h-0 flex-1 flex-col rounded-lg border border-line bg-surface">
          <DisplayBar
            actions={
              <>
                {mode !== 'operations' && !baseline && <ColumnsButton onClick={() => setChoosing(true)} />}
                <CompareMenu dateRange={dateRange} value={search.compare} onChange={(compare) => change({ compare })} />
              </>
            }
          >
            <Segmented
              label="Show as"
              options={MODES}
              value={mode}
              onChange={(show) => change({ show: show === 'spans' ? undefined : show, compare: undefined })}
            />
            {total !== undefined && (
              <span role="status" className="text-xs text-muted">
                {formatNumber(total)} {total === 1 ? thing : `${thing}s`} matching filters
              </span>
            )}
          </DisplayBar>
          {search.compare && baseline ? (
            <>
              <CompareBar
                current={dateRange}
                baseline={baseline}
                comparison={search.compare}
                timeZone={timeZone}
                onExit={() => change({ compare: undefined })}
              />
              <OperationsCompare filter={base} baseline={baseline} />
            </>
          ) : mode === 'operations' ? (
            <Operations filter={base} />
          ) : list.error && !list.data ? (
            <ErrorState error={list.error} onRetry={() => void list.refetch()} />
          ) : !list.data ? (
            <div aria-hidden className="flex flex-col gap-3 p-3">
              {Array.from({ length: 10 }, (_, index) => (
                <Skeleton key={index} />
              ))}
            </div>
          ) : spans.length === 0 ? (
            <EmptyState
              icon={<Waypoints size={20} aria-hidden />}
              title={`No ${thing}s found`}
              action={<Button onClick={() => setRange(zoom(dateRange, 2))}>Expand time range</Button>}
            >
              Choose a longer time or fewer filters.
            </EmptyState>
          ) : (
            <SpanList
              label={mode === 'traces' ? 'Traces' : 'Spans'}
              spans={spans}
              columns={columns}
              onColumns={setColumns}
              timeZone={timeZone}
              sort={{ by: search.order ?? 'timestamp', isAscending }}
              onSort={(by) => {
                const isSame = by === (search.order ?? 'timestamp')
                change({ order: by === 'duration' ? by : undefined, ascending: (isSame && !isAscending) || undefined })
              }}
              open={search.trace === undefined ? null : { trace: search.trace, span: mode === 'traces' ? undefined : search.span }}
              onOpen={(span) => change(toTrace(span))}
              linkOf={(span) => linkOf(toTrace(span))}
              onEnd={onEnd}
              onVisible={setSeen}
              className={cx('flex-1 max-md:h-[70dvh] max-md:flex-none', list.isPlaceholderData && 'opacity-60')}
              end={
                <div className="px-3 py-2 text-xs text-muted">
                  {isFetchNextPageError ? (
                    <span className="flex items-center gap-2 text-danger">
                      More could not be loaded.
                      <Button size="sm" onClick={() => void fetchNextPage()}>
                        Try again
                      </Button>
                    </span>
                  ) : (
                    isFetchingNextPage && 'Loading more…'
                  )}
                </div>
              }
            />
          )}
        </section>
      </div>
      <TraceDrawer
        traceId={search.trace}
        at={search.ts ?? null}
        span={search.span}
        onSpan={(span) => change({ span: span.span_id })}
        onClose={() => change({ trace: undefined, span: undefined, ts: undefined })}
        actions={actions}
        linkOf={linkOf}
      />
      {isChoosing && (
        <SpanColumnsDialog
          columns={columns}
          dateRange={dateRange}
          onClose={() => setChoosing(false)}
          onSave={(next) => {
            setColumns(next)
            setChoosing(false)
          }}
        />
      )}
    </div>
  )
}

/** One trace over the list, which stays as it is. */
function TraceDrawer({
  traceId,
  at,
  span,
  onSpan,
  onClose,
  actions,
  linkOf,
}: {
  traceId: string | undefined
  at: string | null
  span: string | undefined
  onSpan: (span: Span) => void
  onClose: () => void
  actions: AttributeActions
  linkOf: (one: Pick<TracesSearch, 'trace' | 'span' | 'ts'>) => string
}) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [isFull, setFull] = useState(false)
  const trace = useTrace(traceId ?? '', at)
  return (
    <Drawer
      name="trace"
      share={0.9}
      open={traceId !== undefined}
      onClose={onClose}
      isFull={isFull}
      title={trace.root?.name ?? 'Trace'}
      description={traceId !== undefined && <TraceFacts traceId={traceId} trace={trace} />}
      actions={
        traceId !== undefined && (
          <>
            <IconButton
              label="Copy link to trace"
              icon={<Link2 size={16} aria-hidden />}
              onClick={() => copy(linkOf({ trace: traceId, span, ts: at ?? trace.root?.timestamp }), 'link')}
            />
            <IconButton
              label="Open full page"
              icon={<SquareArrowOutUpRight size={16} aria-hidden />}
              onClick={() => void navigate({ to: '/project/$teamId/traces/$traceId', params: { teamId, traceId }, search: { span, ts: at ?? undefined } })}
            />
          </>
        )
      }
    >
      {traceId !== undefined && (
        <TraceView key={traceId} trace={trace} selected={span} onSelect={onSpan} actions={actions} isFull={isFull} onFull={setFull} />
      )}
    </Drawer>
  )
}
