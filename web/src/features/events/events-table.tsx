import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { CirclePlay, Columns3, Database, ListTree, RefreshCw } from 'lucide-react'
import { type ReactNode, useRef, useState } from 'react'

import { explainQueryError } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Button, ButtonAnchor, IconButton, LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { FilterBar } from '@/components/filter-bar'
import type { PropertyFilter } from '@/components/property-filter'
import { EventPicker } from '@/components/series/event-picker'
import { EmptyState, ErrorState } from '@/components/states'
import { Switch } from '@/components/switch'
import { PersonName } from '@/features/persons/person-card'
import { RecordingDialog, type PlayedRecording } from '@/features/replay/recording-dialog'
import { formatNumber, plural } from '@/lib/format'
import { stringifySearch } from '@/lib/search'

import { EventName, Filterable, filterOfCell, IdCell, TimeCell, ValueCell } from './cells'
import { isTime, type Order, useColumnMenus } from './column-menu'
import { ColumnsDialog, type ProjectDefault } from './columns-dialog'
import { DataGrid, type GridColumn } from './data-grid'
import { EventBody } from './event-body'
import { eventMenu } from './event-menu'
import { type EventSearch, filtersOf, readOrder, readViewFilters } from './event-search'
import { codeOf, type EventFilters, fetchExport, type GridRow, isAggregate, longerThan, propertyIn, type Scope, titleOf, useEvents } from './explore'
import { ExportMenu } from './export-menu'
import { EVENT_COLUMNS } from './kinds'
import { PlayButton } from './play-button'
import { toSql } from './to-sql'
import { TableTools, useFilterKey } from './tools'
import { ViewPicker, type ReadyView } from './view-picker'
import type { ViewContext, ViewState } from './views'

interface EventsTableProps {
  label: string
  /** For saved views, and for what this browser remembers. */
  context: ViewContext
  search: EventSearch
  onChange: (change: Partial<EventSearch>) => void
  /** What counts as long as nobody has chosen anything. */
  defaults: { columns: readonly string[]; date_from: string }
  /** Always counts, such as one person. */
  scope?: Scope
  /** The same as `scope`, as SQL. */
  scopeSql?: readonly string[]
  /** Of the link to the recordings that fit. */
  replay?: Record<string, unknown>
  /** The event is given, so nobody can pick one. */
  onlyEvent?: string
  ready?: readonly ReadyView[]
  forAll?: ProjectDefault | undefined
  selectedKey?: string | null
  /** More buttons in the row with the export. */
  extra?: ReactNode
  /** Has a button that takes all filters away. */
  canReset?: boolean
}

/** The table of the explorer, also for the events of one person, group or session. */
export function EventsTable({
  label,
  context,
  search,
  onChange,
  defaults,
  scope = {},
  scopeSql = [],
  replay,
  onlyEvent,
  ready = [],
  forAll,
  selectedKey = null,
  extra,
  canReset = false,
}: EventsTableProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [isConfiguring, setConfiguring] = useState(false)
  const [playing, setPlaying] = useState<PlayedRecording | null>(null)
  const bar = useRef<HTMLDivElement>(null)
  useFilterKey(bar)

  const columns = search.columns ?? [...defaults.columns]
  const range = { date_from: search.date_from ?? defaults.date_from, date_to: search.date_to ?? null }
  const usualTests = team.test_account_filters_default_checked
  const filters = search.filters ?? []
  const wanted: EventFilters = {
    event: onlyEvent ?? search.event ?? null,
    action: search.action ?? null,
    properties: filters,
    range,
    withoutTests: search.without_tests ?? usualTests,
    sort: search.sort ?? null,
    ascending: search.ascending ?? false,
  }
  const { rows, error, isLoading, more, seconds, query } = useEvents(team.id, wanted, columns, scope)
  const problem = error && explainQueryError(error)
  const reload = () => void client.resetQueries({ queryKey: ['events', team.id] })
  const order: Order = { column: wanted.sort, ascending: wanted.ascending }
  const setOrder = ({ column, ascending }: Order) =>
    // The newest first is the usual order, so it does not have to be in the address.
    column === null || (codeOf(column) === 'timestamp' && !ascending) ? { sort: undefined, ascending: undefined } : { sort: codeOf(column) === 'timestamp' ? undefined : column, ascending: ascending || undefined }
  const menus = useColumnMenus({
    name: context,
    teamId: team.id,
    kind: EVENT_COLUMNS,
    columns,
    order: { column: wanted.sort ?? (wanted.ascending ? 'timestamp' : null), ascending: wanted.ascending },
    usual: { column: 'timestamp', ascending: false },
    onChange: ({ columns: next, order: by }) => onChange({ ...(next && { columns: next }), ...(by && setOrder(by)) }),
  })
  const addFilter = (filter: PropertyFilter) => onChange({ filters: [...filters, filter] })

  const shown = columns.map((column, index): GridColumn<GridRow> => ({
    id: column,
    title: titleOf(column),
    code: codeOf(column),
    width: widthOf(codeOf(column)),
    menu: menus.menuOf(column),
    order: menus.orderOf(column),
    cell: (row) => <EventCell column={column} value={row.values[index]} row={row} zone={team.timezone} isAbsolute={menus.isAbsolute} onFilter={addFilter} onEvent={onlyEvent === undefined ? (event) => onChange({ event, action: undefined, action_name: undefined }) : undefined} />,
  }))

  const state: ViewState = {
    columns,
    filters: filtersOf(search),
    order_by: order.column === null && !order.ascending ? null : [`${order.column ?? 'timestamp'} ${order.ascending ? 'ASC' : 'DESC'}`],
  }
  const applyView = (view: ViewState, id: string | undefined) => {
    const by = readOrder(view.order_by)
    onChange({ ...readViewFilters(view.filters), columns: view.columns, ...setOrder(by ?? { column: null, ascending: false }), view: id })
  }
  const longer = longerThan(range)
  const isNarrow = Object.keys(filtersOf(search)).length > 0
  const sql = toSql(wanted, columns, scopeSql)
  const isCounted = columns.some(isAggregate)
  const eventFilter = {
    ...(wanted.event !== null && { event: wanted.event }),
    ...(wanted.action !== null && { action: wanted.action, name: search.action_name }),
    ...(filters.length > 0 && { properties: filters }),
  }
  const replayLink = `/project/${team.id}/replay${stringifySearch({
    from: range.date_from,
    ...(range.date_to !== null && { to: range.date_to }),
    ...replay,
    ...(Object.keys(eventFilter).length > 0 && { event_filters: [eventFilter] }),
  })}`
  return (
    <>
      <TableTools
        filters={
          <div ref={bar} className="contents">
            <FilterBar teamId={team.id} groups={['event_properties', 'person_properties', 'group_properties', 'session_properties', 'cohorts', 'elements', 'feature_flags', 'event_metadata', 'sql']} filters={filters} onChange={(next) => onChange({ filters: next.length > 0 ? next : undefined })} {...(wanted.event !== null && { eventNames: [wanted.event] })}>
              <DateRangePicker value={range} onChange={({ date_from, date_to }) => onChange({ date_from: date_from ?? 'all', date_to: date_to ?? undefined })} />
              {onlyEvent === undefined && (
                <div className="w-56">
                  <EventPicker
                    teamId={team.id}
                    aria-label="Event or action"
                    value={wanted.action === null ? { type: 'event', event: wanted.event } : { type: 'action', id: wanted.action, name: search.action_name ?? `Action ${wanted.action}` }}
                    onChange={(entity) =>
                      onChange(
                        entity.type === 'event'
                          ? { event: entity.event ?? undefined, action: undefined, action_name: undefined }
                          : { event: undefined, action: entity.id, action_name: entity.name },
                      )
                    }
                  />
                </div>
              )}
            </FilterBar>
            <ViewPicker teamId={team.id} context={context} state={state} viewId={search.view} ready={ready} onPick={applyView} />
          </div>
        }
        filtersEnd={
          <>
            <Switch label="Filter out internal and test users" checked={wanted.withoutTests} onChange={(on) => onChange({ without_tests: on === usualTests ? undefined : on })} />
          </>
        }
        tools={
          <>
            <Button icon={<RefreshCw size={14} aria-hidden />} loading={isLoading} onClick={reload}>
              Reload
            </Button>
            {rows && (
              <span className="text-xs text-muted tabular-nums">
                {plural(rows.length, isCounted ? 'row' : 'event')}
                {more.hasMore && ' or more'}
                {seconds !== undefined && ` in ${seconds < 0.1 ? '< 0.1' : formatNumber(Math.round(seconds * 10) / 10)} s`}
              </span>
            )}
          </>
        }
        toolsEnd={
          <>
            {canReset && (
              <Button disabledReason={isNarrow ? undefined : 'No active filters'} onClick={() => onChange(readViewFilters({}))}>
                Reset all filters
              </Button>
            )}
            {extra}
            <Button icon={<Columns3 size={14} aria-hidden />} onClick={() => setConfiguring(true)}>
              Configure columns
            </Button>
            <ButtonAnchor
              icon={<CirclePlay size={14} aria-hidden />}
              href={replayLink}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey) return
                event.preventDefault()
                void navigate({ href: replayLink })
              }}
            >
              View replays
            </ButtonAnchor>
            <ExportMenu
              title={label}
              columns={columns}
              titleOf={titleOf}
              loaded={rows?.map(({ values }) => values)}
              fetchRows={(some, signal) => fetchExport(team.id, query, some, signal)}
              all={isCounted ? columns : ['*', 'person']}
              {...(!isCounted && { toObject: wholeEvent })}
            />
            <IconButton
              variant="secondary"
              label="Open as SQL"
              icon={<Database size={14} aria-hidden />}
              disabledReason={sql === null ? 'A part of this query has no SQL of its own, such as the filter for test users.' : undefined}
              onClick={() => sql !== null && void navigate({ href: `/project/${team.id}/sql${stringifySearch({ q: sql })}` })}
            />
          </>
        }
      />
      {problem && !rows ? (
        <div className="rounded-lg border border-line bg-surface">
          <ErrorState title={problem.title} error={new Error(problem.detail)} {...(problem.canRetry && { onRetry: reload })} />
        </div>
      ) : (
        <DataGrid
          label={label}
          name={context}
          noun={isCounted ? 'row' : 'event'}
          columns={shown}
          rows={rows}
          rowKey={({ key }) => key}
          pinned={menus.pinned}
          selectedKey={selectedKey}
          isDanger={({ event }) => event?.name === '$exception'}
          expand={isCounted ? undefined : ({ event }) => event && <div className="p-3"><EventBody teamId={team.id} timezone={team.timezone} eventKey={event} onFilter={addFilter} /></div>}
          {...(!isCounted && {
            rowMenu: ({ event }: GridRow) => (event ? eventMenu(event, { teamId: team.id, client, go: (href) => void navigate({ href }) }) : []),
            rowActions: ({ event }: GridRow) => <PlayButton sessionId={event?.sessionId} onPlay={(sessionId) => setPlaying({ sessionId, at: event?.timestamp })} />,
          })}
          more={more}
          empty={
            <EmptyState
              icon={<ListTree size={20} aria-hidden />}
              title="No events found"
              action={
                longer ? (
                  <Button variant="primary" onClick={() => onChange({ date_from: longer.date_from })}>
                    {longer.label}
                  </Button>
                ) : (
                  <LinkButton to="/project/$teamId/settings/install" params={{ teamId: team.id }}>
                    How to send events
                  </LinkButton>
                )
              }
            >
              Try changing the date range, or pick another action, event or filter.
            </EmptyState>
          }
        />
      )}
      {menus.dialog}
      <ColumnsDialog
        teamId={team.id}
        kind={EVENT_COLUMNS}
        open={isConfiguring}
        onClose={() => setConfiguring(false)}
        columns={columns}
        defaults={defaults.columns}
        forAll={forAll}
        onSave={(next) => {
          const isSortGone = wanted.sort !== null && !next.some((column) => codeOf(column) === codeOf(wanted.sort ?? ''))
          onChange({ columns: next, ...(isSortGone && { sort: undefined, ascending: undefined }) })
        }}
      />
      <RecordingDialog recording={playing} onClose={() => setPlaying(null)} />
    </>
  )
}

const widthOf = (code: string) => (code.startsWith('coalesce') ? 340 : isTime(code) ? 160 : code === 'event' ? 260 : 200)

/** The names of `*` and of the person, side by side. */
const wholeEvent = ([event, person]: unknown[]): Record<string, unknown> => {
  const { properties: ofPerson, uuid: personId } = (person ?? {}) as { properties?: unknown; uuid?: unknown }
  return { ...(event as Record<string, unknown>), person_id: personId ?? null, person_properties: ofPerson ?? null }
}

interface EventCellProps {
  column: string
  value: unknown
  row: GridRow
  zone: string
  isAbsolute: boolean
  onFilter: (filter: PropertyFilter) => void
  onEvent: ((event: string) => void) | undefined
}

function EventCell({ column, value, row: { event }, zone, isAbsolute, onFilter, onEvent }: EventCellProps) {
  const code = codeOf(column)
  if (code === 'event' && typeof value === 'string') {
    const name = <EventName name={value} element={event?.element} />
    return onEvent ? <Filterable onFilter={() => onEvent(value)}>{name}</Filterable> : name
  }
  if (code === 'person_display_name' || code === 'person') {
    const { distinct_id: own } = (typeof value === 'object' && value !== null ? value : {}) as { distinct_id?: unknown }
    const distinctId = event?.distinctId ?? (typeof own === 'string' ? own : '')
    return <PersonName person={distinctId === '' ? undefined : { distinctId }} />
  }
  if (isTime(code)) return <TimeCell value={value} zone={zone} isAbsolute={isAbsolute} />
  if (['distinct_id', 'person_id', 'uuid'].includes(code) && typeof value === 'string') return <IdCell id={value} />
  if ((code === '$session_id' || code === 'properties.$session_id') && typeof value === 'string' && value !== '') return <SessionLink id={value} />
  const filter = filterOfCell(column, value)
  const content = <ValueCell value={value} property={propertyIn(code)?.key} />
  return filter ? <Filterable onFilter={() => onFilter(filter)}>{content}</Filterable> : content
}

export function SessionLink({ id }: { id: string }) {
  const { team } = useCurrentProject()
  return (
    <IdCell id={id}>
      <Link to="/project/$teamId/activity/sessions/$sessionId" params={{ teamId: team.id, sessionId: id }} className="hover:text-accent hover:underline">
        {id}
      </Link>
    </IdCell>
  )
}
