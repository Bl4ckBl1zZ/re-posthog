import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { Maximize, Minimize, RefreshCw, ScrollText } from 'lucide-react'
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'
import type { DateRange } from '@/lib/date-range'
import { formatNumber, plural } from '@/lib/format'
import { useShortcut } from '@/lib/shortcuts'
import { useIsPhone } from '@/lib/use-phone'

import { copy, type LogContext, toSearch } from './actions'
import {
  type AttributeFilter,
  type FilterType,
  LEVELS,
  type Log,
  logBarsQuery,
  logCountQuery,
  type LogsFilter,
  logsQuery,
  oneLogQuery,
} from './api'
import type { AttributeActions } from './attributes'
import { ColumnsDialog } from './columns-dialog'
import { exportCsv, isColumn, saveLogs, useLogColumns } from './columns'
import { isBusy, ResizeHandle, Segmented } from './controls'
import { ColumnsButton, DisplayBar, ExportMenu, Legend, LiveTail, RailToggle, ViewSettings } from './display-bar'
import { Drawer } from './drawer'
import { FacetRail } from './facet-rail'
import { withFilter } from './filter-list'
import { AddFilter, Chip, ChipRow, FilterChips } from './filters'
import { filtersOf, GroupBy, Groups } from './groups'
import { LogDrawer } from './log-details'
import { LogList, type LogListHandle } from './log-list'
import { PatternCompare, Patterns } from './patterns'
import { RecentFilters, SearchBox } from './query-bar'
import { type LogsSearch, readLogsSearch, toLogsFilter } from './search'
import { isFlag, isNumber, useStored } from './stored'
import { around, isRolling, zoom } from './time-range'
import { TimeRangePicker } from './time-range-picker'
import { useTimeZone } from './time-zone'
import { useLiveLogs } from './use-live-logs'
import { ChartSection, ChartState, VolumeChart } from './volume-chart'

const LEAST_RAIL = 120
const MODES = [
  { value: 'logs', label: 'Logs' },
  { value: 'patterns', label: 'Patterns' },
  { value: 'group', label: 'Group' },
] as const
const NO_LOGS: Log[] = []
const MOST_PINS = 50
const isLogs = (value: unknown): value is Log[] =>
  Array.isArray(value) &&
  value.every((item: unknown) => typeof item === 'object' && item !== null && 'uuid' in item && 'attributes' in item && 'resource_attributes' in item)

const orNone = <Item,>(items: Item[]) => (items.length > 0 ? items : undefined)
/** Every key, so that nothing of the search before stays. */
export const onlyThis = (search: LogsSearch): LogsSearch => ({ ...readLogsSearch({}), ...search })
export const columnOf = (type: FilterType, key: string) => `${type.includes('resource') ? 'resource_attributes' : 'attributes'}.${key}`

interface LogsViewerProps {
  search: LogsSearch
  onChange: (next: Partial<LogsSearch>) => void
  /** Always applied, and not shown as a chip: the logs of one person or trace. */
  scope?: Partial<LogsFilter>
  /** Part of another page: without keys, pins and the focus on the search. */
  isEmbedded?: boolean
  /** The log to begin at. */
  focus?: string
  /** Buttons at the end of the search, such as saved views. */
  actions?: ReactNode
}

/** Search, chart, facets and list of logs. What it shows is all in `search`. */
export function LogsViewer({ search, onChange, scope, isEmbedded = false, focus, actions }: LogsViewerProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const isPhone = useIsPhone()
  const [timeZone] = useTimeZone()
  const [columns, setColumns] = useLogColumns()
  const [isWrapped, setWrapped] = useStored('wrap', true, isFlag)
  const [hasRail, setRail] = useStored('rail', true, isFlag)
  const [hasPhoneRail, setPhoneRail] = useState(false)
  const [railWidth, setRailWidth] = useStored('rail-width', 240, isNumber)
  const [pins, setPins] = useStored('pins', NO_LOGS, isLogs)
  const [isFull, setFull] = useState(false)
  const [isLive, setLive] = useState(false)
  const [refreshed, setRefreshed] = useState(0)
  const [cursor, setCursor] = useState<string | null>(focus ?? search.open ?? null)
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set())
  const [prettified, setPrettified] = useState<ReadonlySet<string>>(new Set())
  const [seen, setSeen] = useState<{ from: number; to: number } | null>(null)
  const [context, setContext] = useState<LogContext | null>(null)
  const [isChoosing, setChoosing] = useState(false)
  const body = useRef<HTMLDivElement>(null)
  const list = useRef<LogListHandle>(null)

  const mode = search.show ?? 'logs'
  const isEarliestFirst = search.order === 'earliest'
  const fixed = JSON.stringify(scope ?? {})
  const filter = useMemo<LogsFilter>(() => {
    const own = toLogsFilter(search)
    const extra = JSON.parse(fixed) as Partial<LogsFilter>
    const all = [...(extra.filterGroup ?? []), ...(own.filterGroup ?? [])]
    return { ...own, ...extra, dateRange: own.dateRange, ...(all.length > 0 && { filterGroup: all }) }
    // Whether a log is open and what else the address has does not change what is asked for.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fixed, search.from, search.to, search.q, search.levels, search.services, search.filters, search.session, search.person])
  const { dateRange } = filter

  const liveReason = isEarliestFirst
    ? 'Live tail needs the newest logs first.'
    : isRolling(dateRange)
      ? null
      : 'Live tail needs a time range that ends now, such as the last hour.'
  const isTailing = isLive && liveReason === null && mode === 'logs'
  const live = useLiveLogs(teamId, filter, isTailing, `${JSON.stringify(filter)}${refreshed}`)
  const query = logsQuery(teamId, { ...filter, ...(isEarliestFirst && { orderBy: 'earliest' as const }) })
  const found = useInfiniteQuery({ ...query, enabled: mode === 'logs' })
  const count = useQuery(logCountQuery(teamId, filter))
  const bars = useQuery(logBarsQuery(teamId, filter))
  const loaded = useMemo(() => {
    const older = found.data?.pages.flatMap(({ results }) => results) ?? NO_LOGS
    if (live.logs.length === 0 || isEarliestFirst) return older
    const known = new Set(older.map(({ uuid }) => uuid))
    return [...live.logs.filter(({ uuid }) => !known.has(uuid)), ...older]
  }, [found.data, live.logs, isEarliestFirst])

  const refresh = () => {
    setRefreshed((before) => before + 1)
    // Only the first page again, however far somebody has scrolled.
    queryClient.setQueryData(query.queryKey, (data) => data && { pages: data.pages.slice(0, 1), pageParams: data.pageParams.slice(0, 1) })
    void queryClient.invalidateQueries({ queryKey: ['logs', teamId] })
  }

  // A log of a link can be far from what the list shows.
  const inList = loaded.find(({ uuid }) => uuid === search.open) ?? pins.find(({ uuid }) => uuid === search.open)
  const alone = useQuery({
    ...oneLogQuery(teamId, search.open ?? '', search.at === undefined ? dateRange : around(search.at, 5)),
    enabled: search.open !== undefined && inList === undefined && !found.isPending,
  })
  const open = search.open === undefined ? null : (inList ?? alone.data ?? null)
  const show = (log: Log | null) => {
    if (log) setCursor(log.uuid)
    onChange(log ? { open: log.uuid, at: log.timestamp } : { open: undefined, at: undefined })
  }

  // The list begins at the log of the link, once it is there.
  const wanted = useRef(focus ?? search.open)
  useEffect(() => {
    const index = loaded.findIndex(({ uuid }) => uuid === wanted.current)
    if (index < 0) return
    wanted.current = undefined
    list.current?.scrollTo(index)
  }, [loaded])

  // Columns of a link are kept like all others.
  const brought = search.columns
  useEffect(() => {
    if (brought === undefined) return
    const added = brought.filter((id) => isColumn(id) && !columns.some((column) => column.id === id))
    if (added.length > 0) setColumns([...columns, ...added.map((id) => ({ id }))])
    onChange({ columns: undefined })
  }, [brought, columns, setColumns, onChange])

  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = found
  const onEnd = useCallback(() => {
    if (hasNextPage && !isFetchingNextPage && !isFetchNextPageError) void fetchNextPage()
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage])

  const pinned = new Set(pins.map(({ uuid }) => uuid))
  const onPin = (log: Log) => setPins(pinned.has(log.uuid) ? pins.filter(({ uuid }) => uuid !== log.uuid) : [...pins, log].slice(-MOST_PINS))
  const onPretty = (uuid: string) => {
    const next = new Set(prettified)
    if (!next.delete(uuid)) next.add(uuid)
    setPrettified(next)
  }
  const onContext = (next: LogContext) => {
    // A second drawer over the first would only hide it.
    if (isEmbedded) return onChange(onlyThis(next.search))
    onChange({ open: undefined, at: undefined })
    setContext(next)
  }
  const filters = search.filters ?? []
  const actionsOf: AttributeActions = {
    product: 'logs',
    dateRange,
    onFilter: (added) => onChange({ filters: withFilter(filters, added) }),
    hasColumn: (type, key) => columns.some(({ id }) => id === columnOf(type, key)),
    onColumn: (type, key) => {
      const id = columnOf(type, key)
      setColumns(columns.some((column) => column.id === id) ? columns.filter((column) => column.id !== id) : [...columns, { id }])
    },
  }

  const chosen = () => [...new Map([...pins, ...loaded].filter(({ uuid }) => selected.has(uuid)).map((log) => [log.uuid, log])).values()]
  const saving = useMutation({
    mutationFn: () => exportCsv(teamId, filter, columns),
    onSuccess: (hasMore) => hasMore && toast.success('The first 10,000 logs were saved', 'Choose a shorter time or more filters to get the others.'),
    onError: (error) => toast.error('Could not export', error.message),
  })

  const move = (by: number) => {
    const at = loaded.findIndex(({ uuid }) => uuid === cursor)
    const index = Math.min(loaded.length - 1, Math.max(0, at < 0 ? 0 : at + by))
    const log = loaded[index]
    if (!log) return
    list.current?.scrollTo(index)
    if (search.open === undefined) setCursor(log.uuid)
    else show(log)
  }
  const isKeyed = !isEmbedded && mode === 'logs' && context === null
  const keys = { enabled: isKeyed, group: 'Logs' }
  useShortcut('j', 'Next log', () => move(1), keys)
  useShortcut('k', 'Previous log', () => move(-1), keys)
  useShortcut('p', 'Prettify the log', () => cursor !== null && onPretty(cursor), keys)
  useShortcut('h', 'Scroll the log to the left', () => cursor !== null && list.current?.scrollRow(cursor, -1), keys)
  useShortcut('l', 'Scroll the log to the right', () => cursor !== null && list.current?.scrollRow(cursor, 1), keys)
  useShortcut('r', 'Refresh', refresh, { enabled: !isEmbedded, group: 'Logs' })
  const onKey = useRef<(event: KeyboardEvent) => void>(undefined)
  useEffect(() => {
    onKey.current = (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || isBusy(event.target)) return
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        if (event.target instanceof Element && event.target.closest('[role=dialog], [role=separator], [role=tablist]')) return
        event.preventDefault()
        return move(event.key === 'ArrowDown' ? 1 : -1)
      }
      if (event.key === 'Escape' && isFull && search.open === undefined) return setFull(false)
      // These belong to the button or link that has the focus.
      if (event.target instanceof Element && event.target.closest('button, a, [role=checkbox], [role=switch], [role=dialog], [role=separator]')) return
      const log = loaded.find(({ uuid }) => uuid === cursor)
      if (!log) return
      if (event.key === 'Enter') show(search.open === log.uuid ? null : log)
      else if (event.key === ' ') {
        event.preventDefault()
        const next = new Set(selected)
        if (!next.delete(log.uuid)) next.add(log.uuid)
        setSelected(next)
      }
    }
  })
  useEffect(() => {
    if (!isKeyed) return
    const listen = (event: KeyboardEvent) => onKey.current?.(event)
    window.addEventListener('keydown', listen)
    return () => window.removeEventListener('keydown', listen)
  }, [isKeyed])

  const setRange = (range: DateRange) => onChange(toSearch(range))
  const isRailOpen = isPhone ? hasPhoneRail : hasRail
  const toggleRail = isPhone ? setPhoneRail : setRail
  const rows = {
    columns,
    onColumns: setColumns,
    timeZone,
    isWrapped,
    isEarliestFirst,
    cursor,
    open: search.open ?? null,
    onOpen: (log: Log) => show(search.open === log.uuid ? null : log),
    selected,
    onSelected: setSelected,
    pinned,
    onPin,
    prettified,
    onPretty,
    onContext,
  }
  const hasChips = !!(search.levels?.length || search.services?.length || filters.length > 0 || search.session || search.person)
  const total = count.data?.count

  return (
    <div className={cx('flex min-h-0 flex-1 flex-col gap-2', isFull && 'fixed inset-0 z-20 overflow-y-auto bg-page p-3')}>
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-[min(18.75rem,100%)] flex-1">
          <SearchBox
            label="Search logs"
            placeholder="Search logs…"
            value={search.q ?? ''}
            onChange={(q) => onChange({ q: q || undefined })}
            autoFocus={!isEmbedded && !isPhone && search.open === undefined}
          />
        </div>
        <AddFilter product="logs" dateRange={dateRange} filters={filters} onChange={(next) => onChange({ filters: orNone(next) })} />
        {!isEmbedded && <RecentFilters search={search} onPick={onChange} />}
        {actions}
        <span className="flex items-center gap-1">
          <TimeRangePicker value={dateRange} onChange={setRange} />
          <IconButton
            variant="secondary"
            label="Refresh"
            loading={found.isFetching && !found.isFetchingNextPage}
            icon={<RefreshCw size={16} aria-hidden />}
            onClick={refresh}
          />
          {!isEmbedded && (
            <IconButton
              variant="secondary"
              label={isFull ? 'Leave full screen' : 'Full screen'}
              icon={isFull ? <Minimize size={16} aria-hidden /> : <Maximize size={16} aria-hidden />}
              onClick={() => setFull(!isFull)}
            />
          )}
        </span>
      </div>
      <ChipRow isEmpty={!hasChips}>
        {!!search.levels?.length && (
          <Chip name="level" onRemove={() => onChange({ levels: undefined })}>
            <span className="truncate px-1.5">Level is {search.levels.join(', ')}</span>
          </Chip>
        )}
        {!!search.services?.length && (
          <Chip name="service" onRemove={() => onChange({ services: undefined })}>
            <span className="truncate px-1.5">Service is {search.services.join(', ')}</span>
          </Chip>
        )}
        <FilterChips product="logs" dateRange={dateRange} filters={filters} onChange={(next) => onChange({ filters: orNone(next) })} />
        {search.session && (
          <Chip name={`session ${search.session}`} onRemove={() => onChange({ session: undefined })}>
            <span className="truncate px-1.5">Session {search.session}</span>
          </Chip>
        )}
        {search.person && (
          <Chip name={`person ${search.person}`} onRemove={() => onChange({ person: undefined })}>
            <span className="truncate px-1.5">Person {search.person}</span>
          </Chip>
        )}
      </ChipRow>
      {search.lost && (
        <Banner tone="warning">
          This address had filters where one of several is enough. They cannot be shown here and were left out.{' '}
          <Button size="sm" onClick={() => onChange({ lost: undefined })}>
            OK
          </Button>
        </Banner>
      )}
      <ChartSection name="logs-chart" title="Volume over time" isPart={isEmbedded}>
        <ChartState error={bars.data ? null : bars.error} isLoading={!bars.data} isEmpty={bars.data?.every(({ count: one }) => one === 0) ?? false} onRetry={() => void bars.refetch()}>
          <VolumeChart
            label="Logs over time"
            bars={bars.data ?? []}
            by="severity"
            order={LEVELS}
            timeZone={timeZone}
            loading={bars.isPlaceholderData}
            onZoom={setRange}
            visible={mode === 'logs' && loaded.length > 0 ? seen : null}
          />
        </ChartState>
      </ChartSection>
      <div ref={body} className="flex min-h-0 flex-1 flex-col border-t border-line pt-2 md:flex-row">
        {isRailOpen && (
          <>
            <div
              className="flex min-h-0 shrink-0 flex-col overflow-y-auto pr-1 max-md:mb-2 max-md:max-h-80"
              style={isPhone ? undefined : { width: Math.max(LEAST_RAIL, railWidth), maxWidth: '40%' }}
            >
              <h2 className="sr-only">Filters</h2>
              <FacetRail filter={filter} search={search} onChange={onChange} />
            </div>
            {!isPhone && (
              <ResizeHandle
                label="Width of the filters"
                side="left"
                size={railWidth}
                min={LEAST_RAIL}
                max={(body.current?.clientWidth ?? 1000) * 0.4}
                onChange={(width) => {
                  // Pulled together: closed, and as wide as before when it is opened again.
                  if (width < LEAST_RAIL) {
                    setRail(false)
                    setRailWidth(240)
                  } else setRailWidth(Math.min(width, (body.current?.clientWidth ?? 1000) * 0.4))
                }}
              />
            )}
          </>
        )}
        <section role={isEmbedded ? 'group' : undefined} aria-label="Results" className="flex min-h-0 min-w-0 flex-1 flex-col rounded-lg border border-line bg-surface">
          <DisplayBar
            actions={
              <>
                {mode === 'logs' && (
                  <>
                    <LiveTail isOn={isTailing} reason={liveReason} onChange={setLive} />
                    <ViewSettings isWrapped={isWrapped} onWrap={setWrapped} />
                    <ColumnsButton onClick={() => setChoosing(true)} />
                  </>
                )}
                {mode === 'patterns' && <PatternCompare compare={search.compare} onChange={(compare) => onChange({ compare })} />}
                {mode !== 'group' && (
                  <ExportMenu
                    selected={selected.size}
                    total={total}
                    isSaving={saving.isPending}
                    onCopySelected={() => copy(chosen().map((log) => log.body || JSON.stringify(log.attributes)).join('\n'), plural(selected.size, 'log'))}
                    onSaveSelected={() => saveLogs(chosen(), columns)}
                    onSaveAll={() => saving.mutate()}
                  />
                )}
                {mode === 'logs' && !isEmbedded && !isPhone && <Legend />}
              </>
            }
          >
            <RailToggle isOpen={isRailOpen} onChange={toggleRail} />
            <Segmented
              label="Show as"
              options={MODES}
              value={mode}
              onChange={(next) => onChange({ show: next === 'logs' ? undefined : next })}
            />
            {mode === 'group' && (
              <GroupBy groups={search.groups ?? []} dateRange={dateRange} onChange={(groups) => onChange({ groups: orNone(groups) })} />
            )}
            {mode !== 'patterns' && total !== undefined && (
              <span role="status" className="text-xs text-muted">
                {formatNumber(total)} {total === 1 ? 'log' : 'logs'}
              </span>
            )}
          </DisplayBar>
          {mode === 'patterns' && (
            <Patterns
              filter={filter}
              compare={search.compare}
              timeZone={timeZone}
              onPick={(added: AttributeFilter) => onChange({ filters: withFilter(filters, added), show: undefined })}
            />
          )}
          {mode === 'group' && (
            <Groups
              filter={filter}
              groups={search.groups ?? []}
              timeZone={timeZone}
              onOpen={(values) => onChange({ filters: filtersOf(search.groups ?? [], values).reduce(withFilter, filters), show: undefined })}
            />
          )}
          {mode === 'logs' && (
            <>
              {live.error && (
                <div className="p-2">
                  <Banner tone="warning">New logs do not arrive: {live.error.message}</Banner>
                </div>
              )}
              {!isEmbedded && pins.length > 0 && (
                <section role={isEmbedded ? 'group' : undefined} aria-label="Pinned logs" className="shrink-0 border-b-2 border-line">
                  <div className="flex items-center justify-between px-3 py-1 text-xs text-muted">
                    <span>Pinned ({pins.length})</span>
                    <Button size="sm" variant="ghost" onClick={() => setPins([])}>
                      Unpin all
                    </Button>
                  </div>
                  <LogList {...rows} label="Pinned logs" logs={pins} isPinnedList className="max-h-62.5" />
                </section>
              )}
              {found.error && !found.data ? (
                <ErrorState error={found.error} onRetry={() => void found.refetch()} />
              ) : !found.data ? (
                <div aria-hidden className="flex flex-col gap-2 p-3">
                  {Array.from({ length: 12 }, (_, index) => (
                    <Skeleton key={index} />
                  ))}
                </div>
              ) : loaded.length === 0 ? (
                <EmptyState
                  icon={<ScrollText size={20} aria-hidden />}
                  title="No logs found"
                  action={
                    <span className="flex flex-wrap items-center justify-center gap-3">
                      <Link to="/project/$teamId/logs/settings" params={{ teamId }} className="text-accent hover:underline">
                        Check drop rules
                      </Link>
                      <Button onClick={() => setRange(zoom(dateRange, 2))}>Expand time range</Button>
                    </span>
                  }
                >
                  None match the filters in this time.
                </EmptyState>
              ) : (
                <LogList
                  {...rows}
                  ref={list}
                  label="Logs"
                  logs={loaded}
                  fresh={live.fresh}
                  onOrder={() => onChange({ order: isEarliestFirst ? undefined : 'earliest' })}
                  onVisible={setSeen}
                  onEnd={onEnd}
                  className={cx('flex-1 max-md:h-[70dvh] max-md:flex-none', found.isPlaceholderData && 'opacity-60')}
                  end={
                    <div className="px-3 py-2 text-xs text-muted">
                      {isFetchNextPageError ? (
                        <span className="flex items-center gap-2 text-danger">
                          More could not be loaded.
                          <Button size="sm" onClick={() => void fetchNextPage()}>
                            Try again
                          </Button>
                        </span>
                      ) : isFetchingNextPage ? (
                        'Loading more…'
                      ) : (
                        !hasNextPage && 'No more logs in this time.'
                      )}
                    </div>
                  }
                />
              )}
            </>
          )}
        </section>
      </div>
      <LogDrawer log={open} timeZone={timeZone} actions={actionsOf} onContext={onContext} onClose={() => show(null)} />
      {search.open !== undefined && !open && alone.isFetched && !alone.isFetching && (
        <Banner tone="warning">
          The log of this link is not here. It has expired, or it was never stored.{' '}
          <Button size="sm" onClick={() => show(null)}>
            OK
          </Button>
        </Banner>
      )}
      <ContextDrawer context={context} onClose={() => setContext(null)} />
      {isChoosing && (
        <ColumnsDialog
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

/** Other logs around one, over the page, so that its search stays. */
function ContextDrawer({ context, onClose }: { context: LogContext | null; onClose: () => void }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  return (
    <Drawer
      name="context"
      share={0.85}
      open={context !== null}
      onClose={onClose}
      title={context?.label ?? ''}
      actions={
        context && (
          <Button
            onClick={() => {
              onClose()
              void navigate({ to: '/project/$teamId/logs', params: { teamId }, search: context.search })
            }}
          >
            Open in Logs
          </Button>
        )
      }
    >
      {context && <EmbeddedLogs key={JSON.stringify(context.search)} search={{ ...context.search, open: undefined }} focus={context.search.open} />}
    </Drawer>
  )
}

/** The viewer inside another page, whose address does not change with it. */
export function EmbeddedLogs({ search, scope, focus }: { search: LogsSearch; scope?: Partial<LogsFilter>; focus?: string | undefined }) {
  const [own, setOwn] = useState(search)
  const change = useCallback((next: Partial<LogsSearch>) => setOwn((before) => ({ ...before, ...next })), [])
  return <LogsViewer isEmbedded search={own} onChange={change} {...(scope && { scope })} {...(focus !== undefined && { focus })} />
}
