import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate } from '@tanstack/react-router'
import { Columns3, Link2, ListTree, RefreshCw, Timer } from 'lucide-react'
import { useRef, useState } from 'react'

import { explainQueryError } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { FilterBar } from '@/components/filter-bar'
import type { PropertyFilter } from '@/components/property-filter'
import { SceneHeader } from '@/components/scene'
import { EventPicker } from '@/components/series/event-picker'
import { EmptyState, ErrorState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { PersonName } from '@/features/persons/person-card'
import { type PlayedRecording, RecordingDialog } from '@/features/replay/recording-dialog'
import { copyText } from '@/lib/clipboard'
import { formatDate, formatNumber, plural } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { stringifySearch } from '@/lib/search'

import { Filterable, TimeCell, ValueCell } from './cells'
import { isTime, type Order, useColumnMenus } from './column-menu'
import { ColumnsDialog } from './columns-dialog'
import { DataGrid, type GridColumn } from './data-grid'
import { EVENT_KEYS, type EventSearch, filtersOf, readOrder, readViewFilters } from './event-search'
import { SessionLink } from './events-table'
import { codeOf, DEFAULT_RANGE, fetchExport, isAggregate, longerThan, toText } from './explore'
import { ExportMenu } from './export-menu'
import { SESSION_COLUMNS } from './kinds'
import { ActivityTabs } from './link-tabs'
import { DETAILS, formatSeconds, SESSION_DEFAULTS, type SessionFilters, type SessionRow, useSessions } from './sessions'
import { PlayButton } from './play-button'
import { TableTools, useFilterKey } from './tools'
import { ViewPicker } from './view-picker'
import type { ViewState } from './views'

const route = getRouteApi('/signed-in/project/$teamId/activity/sessions')
const { titleOf } = SESSION_COLUMNS
/** Someone is still there if the last event is this young, in milliseconds. */
const LIVE = 60_000

export function SessionsPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const go = useNavigate()
  const client = useQueryClient()
  const [isConfiguring, setConfiguring] = useState(false)
  const [playing, setPlaying] = useState<PlayedRecording | null>(null)
  const bar = useRef<HTMLDivElement>(null)
  useFilterKey(bar)
  useListMemory({ key: 'sessions', search, navigate: (next) => void navigate({ search: next, replace: true }), keep: [...EVENT_KEYS] })
  const change = (next: Partial<EventSearch>) => void navigate({ search: (before) => ({ ...before, ...next }) })

  const columns = search.columns ?? SESSION_DEFAULTS
  const range = { date_from: search.date_from ?? DEFAULT_RANGE.date_from, date_to: search.date_to ?? null }
  const usualTests = team.test_account_filters_default_checked
  const filters = search.filters ?? []
  const wanted: SessionFilters = {
    event: search.event ?? null,
    action: search.action ?? null,
    properties: filters,
    range,
    withoutTests: search.without_tests ?? usualTests,
    sort: search.sort ?? null,
    ascending: search.ascending ?? false,
  }
  const { rows, query, more, seconds, error, isLoading } = useSessions(team.id, wanted, columns)
  const problem = error && explainQueryError(error)
  const reload = () => void client.resetQueries({ queryKey: ['sessions', team.id] })
  const setOrder = ({ column, ascending }: Order) => ({ sort: column ?? undefined, ascending: (column !== null && ascending) || undefined })
  const menus = useColumnMenus({
    name: 'sessions',
    teamId: team.id,
    kind: SESSION_COLUMNS,
    columns,
    order: { column: wanted.sort, ascending: wanted.ascending },
    usual: { column: '$end_timestamp', ascending: false },
    // It is looked up only for the rows of the page.
    canSort: (column) => codeOf(column) !== 'distinct_id' && codeOf(column) !== '$urls',
    onChange: ({ columns: next, order }) => change({ ...(next && { columns: next }), ...(order && setOrder(order)) }),
  })
  const state: ViewState = {
    columns,
    filters: filtersOf(search),
    order_by: wanted.sort === null ? null : [`${wanted.sort} ${wanted.ascending ? 'ASC' : 'DESC'}`],
  }
  const longer = longerThan(range)
  const isCounted = columns.some(isAggregate)
  const isByEnd = !isCounted && (wanted.sort === null || codeOf(wanted.sort) === '$end_timestamp')
  const addFilter = (filter: PropertyFilter) => change({ filters: [...filters, filter] })

  const shown = columns.map((column, index): GridColumn<SessionRow> => ({
    id: column,
    title: titleOf(column),
    code: codeOf(column),
    width: codeOf(column).endsWith('_url') ? 320 : codeOf(column) === 'session_id' ? 280 : 180,
    menu: menus.menuOf(column),
    order: menus.orderOf(column),
    cell: (row) => <SessionCell column={column} value={row.values[index]} zone={team.timezone} isAbsolute={menus.isAbsolute} onFilter={addFilter} />,
  }))
  return (
    <>
      <ActivityTabs teamId={team.id} />
      <SceneHeader name="Explore sessions" icon={<Timer size={20} aria-hidden />} description="Everything that people did in one visit, with where they came from and how long they stayed." />
      <TableTools
        filters={
          <div ref={bar} className="contents">
            <FilterBar teamId={team.id} groups={['session_properties', 'event_properties', 'person_properties', 'cohorts', 'sql']} filters={filters} onChange={(next) => change({ filters: next.length > 0 ? next : undefined })}>
              <DateRangePicker value={range} onChange={({ date_from, date_to }) => change({ date_from: date_from ?? 'all', date_to: date_to ?? undefined })} />
              <div className="w-56">
                <EventPicker
                  teamId={team.id}
                  aria-label="With this event or action"
                  value={wanted.action === null ? { type: 'event', event: wanted.event } : { type: 'action', id: wanted.action, name: search.action_name ?? `Action ${wanted.action}` }}
                  onChange={(entity) =>
                    change(
                      entity.type === 'event'
                        ? { event: entity.event ?? undefined, action: undefined, action_name: undefined }
                        : { event: undefined, action: entity.id, action_name: entity.name },
                    )
                  }
                />
              </div>
            </FilterBar>
            <ViewPicker
              teamId={team.id}
              context="sessions"
              state={state}
              viewId={search.view}
              onPick={(view, id) => {
                const by = readOrder(view.order_by)
                change({ ...readViewFilters(view.filters), columns: view.columns, ...setOrder(by ?? { column: null, ascending: false }), view: id })
              }}
            />
          </div>
        }
        filtersEnd={<Switch label="Filter out internal and test users" checked={wanted.withoutTests} onChange={(on) => change({ without_tests: on === usualTests ? undefined : on })} />}
        tools={
          <>
            <Button icon={<RefreshCw size={14} aria-hidden />} loading={isLoading} onClick={reload}>
              Reload
            </Button>
            {rows && (
              <span className="text-xs text-muted tabular-nums">
                {plural(rows.length, isCounted ? 'row' : 'session')}
                {more.hasMore && ' or more'}
                {seconds !== undefined && ` in ${seconds < 0.1 ? '< 0.1' : formatNumber(Math.round(seconds * 10) / 10)} s`}
              </span>
            )}
          </>
        }
        toolsEnd={
          <>
            <Button icon={<Columns3 size={14} aria-hidden />} onClick={() => setConfiguring(true)}>
              Configure columns
            </Button>
            <ExportMenu
              title="Sessions"
              columns={columns}
              titleOf={titleOf}
              loaded={rows?.map(({ values }) => values)}
              fetchRows={(some, signal) => fetchExport(team.id, query, some, signal)}
              all={isCounted ? columns : ['session_id', ...DETAILS]}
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
          label="Sessions"
          name="sessions"
          noun={isCounted ? 'row' : 'session'}
          columns={shown}
          rows={rows}
          rowKey={({ key }) => key}
          pinned={menus.pinned}
          sectionOf={isByEnd ? ({ session }) => (session ? formatDate(session.end, team.timezone) : '') : undefined}
          {...(!isCounted && {
            rowMenu: ({ session }: SessionRow) =>
              session
                ? [
                    { label: 'Copy link to session', icon: <Link2 size={14} aria-hidden />, onSelect: () => void copySessionLink(team.id, session.id) },
                    { label: 'View events', icon: <ListTree size={14} aria-hidden />, href: eventsOfSession(team.id, session.id, session.start) },
                  ]
                : [],
            rowActions: ({ session }: SessionRow) =>
              <PlayButton sessionId={session?.id} onPlay={(sessionId) => setPlaying({ sessionId })} />,
          })}
          more={more}
          empty={
            <EmptyState
              icon={<Timer size={20} aria-hidden />}
              title="No sessions found"
              {...(longer && {
                action: (
                  <Button variant="primary" onClick={() => change({ date_from: longer.date_from })}>
                    {longer.label}
                  </Button>
                ),
              })}
            >
              Try changing the date range, or pick another event or filter.
            </EmptyState>
          }
        />
      )}
      {menus.dialog}
      <ColumnsDialog
        teamId={team.id}
        kind={SESSION_COLUMNS}
        open={isConfiguring}
        onClose={() => setConfiguring(false)}
        columns={columns}
        defaults={SESSION_DEFAULTS}
        onSave={(next) => {
          const isSortGone = wanted.sort !== null && !next.some((column) => codeOf(column) === codeOf(wanted.sort ?? ''))
          change({ columns: next, ...(isSortGone && { sort: undefined, ascending: undefined }) })
        }}
      />
      <RecordingDialog
        recording={playing}
        onClose={() => setPlaying(null)}
        title={
          playing && (
            <button type="button" className="hover:text-accent hover:underline" onClick={() => void go({ to: '/project/$teamId/activity/sessions/$sessionId', params: { teamId: team.id, sessionId: playing.sessionId } })}>
              Session {playing.sessionId}
            </button>
          )
        }
      />
    </>
  )
}

/** The explorer with only the events of a session, from its day on. */
export function eventsOfSession(teamId: number, id: string, start: string): string {
  const filters: PropertyFilter[] = [{ type: 'event', key: '$session_id', operator: 'exact', value: [id] }]
  return `/project/${teamId}/activity/explore${stringifySearch({ filters, date_from: start.slice(0, 10) })}`
}

export async function copySessionLink(teamId: number, id: string) {
  try {
    await copyText(new URL(`/project/${teamId}/activity/sessions/${encodeURIComponent(id)}`, window.location.origin).href)
    toast.success('Copied link to session')
  } catch {
    toast.error('Could not copy', 'The browser did not allow it.')
  }
}

const NUMBERS = /^\$(?:\w+_count|num_uniq_urls)$/

function SessionCell({ column, value, zone, isAbsolute, onFilter }: { column: string; value: unknown; zone: string; isAbsolute: boolean; onFilter: (filter: PropertyFilter) => void }) {
  const code = codeOf(column)
  const text = toText(value)
  if (code === 'session_id') return <SessionLink id={text} />
  if (code === 'distinct_id') return text === '' ? <ValueCell value={null} /> : <PersonName person={{ distinctId: text }} />
  if (code === '$end_timestamp') {
    return (
      <span className="inline-flex items-center gap-1.5">
        <TimeCell value={value} zone={zone} isAbsolute={isAbsolute} />
        {Date.now() - Date.parse(text) < LIVE && <Badge tone="success">Live</Badge>}
      </span>
    )
  }
  if (isTime(code)) return <TimeCell value={value} zone={zone} isAbsolute={isAbsolute} />
  if (code === '$session_duration') return <span className="tabular-nums">{formatSeconds(value)}</span>
  if (code === '$is_bounce') return value === null ? <ValueCell value={null} /> : value === true || value === 1 ? 'Yes' : 'No'
  if (NUMBERS.test(code)) return <span className="tabular-nums">{text === '' ? '–' : formatNumber(Number(text))}</span>
  if (Array.isArray(value)) return <span title={value.map(toText).join('\n')}>{value.map(toText).join(', ')}</span>
  const content = <ValueCell value={value} property={code} />
  if (!/^\$[\w$]+$/.test(code) || text === '') return content
  return <Filterable onFilter={() => onFilter({ type: 'session', key: code, operator: 'exact', value: [text] })}>{content}</Filterable>
}

