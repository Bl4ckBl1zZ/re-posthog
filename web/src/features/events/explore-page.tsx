import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { Download, ListTree, RefreshCw } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'

import { explainQueryError } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { saveCsv, saveJson } from '@/charts/core/save-rows'
import { Button, LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Menu, MenuItem } from '@/components/menu'
import { PageHeader } from '@/components/page'
import { isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { EventPicker } from '@/components/series/event-picker'
import { EmptyState, ErrorState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { formatDateTime } from '@/lib/format'

import { ColumnsButton } from './columns'
import { EventDetails } from './event-details'
import {
  codeOf,
  DEFAULT_COLUMNS,
  DEFAULT_RANGE,
  type EventFilters,
  type EventRow,
  EXPORT_ROWS,
  fetchExport,
  parseKey,
  titleOf,
  toKey,
  toText,
  useEvents,
} from './explore'

const route = getRouteApi('/signed-in/project/$teamId/activity/explore')
const COLUMNS_KEY = 'event-columns'

/** What this person chose the last time, for addresses that do not say. */
function lastColumns(): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(COLUMNS_KEY) ?? 'null')
    if (Array.isArray(stored) && stored.length > 0 && stored.every((column) => typeof column === 'string')) return stored
  } catch {
    // Then the usual ones.
  }
  return DEFAULT_COLUMNS
}

export function ExplorePage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const client = useQueryClient()
  const [ownColumns, setOwnColumns] = useState(lastColumns)
  const columns = search.columns ?? ownColumns
  // Rows without a value stay here until they are finished, and only then go into the address.
  const [filters, setFilters] = useState<PropertyFilter[]>(search.filters ?? [])
  const inAddress = JSON.stringify(search.filters ?? [])
  const lastWritten = useRef(inAddress)
  useEffect(() => {
    // Changed by a link or the back button, and not by the editor.
    if (lastWritten.current === inAddress) return
    lastWritten.current = inAddress
    setFilters(JSON.parse(inAddress) as PropertyFilter[])
  }, [inAddress])

  type Search = typeof search
  const change = (next: Partial<Search>, replace = false) =>
    void navigate({ search: (before) => ({ ...before, ...next }), replace })
  const changeFilters = (next: PropertyFilter[]) => {
    setFilters(next)
    const done = next.filter(isComplete)
    lastWritten.current = JSON.stringify(done)
    if (lastWritten.current !== inAddress) change({ filters: done.length > 0 ? done : undefined })
  }

  const range = {
    date_from: search.date_from ?? DEFAULT_RANGE.date_from,
    date_to: search.date_to ?? null,
  }
  const wanted: EventFilters = {
    event: search.event ?? null,
    action: search.action ?? null,
    properties: search.filters ?? [],
    range,
    withoutTests: search.without_tests ?? team.test_account_filters_default_checked,
    sort: search.sort ?? null,
    ascending: search.ascending ?? false,
  }
  const { rows, error, isLoading, more } = useEvents(team.id, wanted, columns)
  const open = useMemo(() => parseKey(search.open), [search.open])
  const problem = error && explainQueryError(error)
  const reload = () => void client.resetQueries({ queryKey: ['events', team.id] })

  const shown: Column<EventRow>[] = [
    {
      id: 'time',
      header: `Time (${team.timezone})`,
      width: '12rem',
      cell: ({ timestamp }) => <span className="tabular-nums">{formatDateTime(timestamp, team.timezone)}</span>,
      sortValue: ({ timestamp }) => timestamp,
    },
    ...columns.map((column, index): Column<EventRow> => ({
      id: column,
      header: titleOf(column),
      width: codeOf(column).startsWith('coalesce') ? '20rem' : '13rem',
      // The server sorts. This only makes the title a button.
      sortValue: ({ values }) => toText(values[index]),
      cell: ({ values }) => <Cell value={values[index]} isName={codeOf(column) === 'event'} />,
    })),
  ]
  return (
    <>
      <PageHeader
        title="Events"
        description="Every event that was stored, with all of its properties."
        actions={
          <>
            <Button icon={<RefreshCw size={14} aria-hidden />} loading={isLoading && rows !== undefined} onClick={reload}>
              Refresh
            </Button>
            <ExportButton teamId={team.id} filters={wanted} columns={columns} />
            <LinkButton to="/project/$teamId/activity/live" params={{ teamId: team.id }}>
              Live events
            </LinkButton>
          </>
        }
      />
      <div className="mb-3 flex flex-col items-start gap-3">
        <div className="flex flex-wrap items-center gap-3">
          <div className="w-56">
            <EventPicker
              teamId={team.id}
              aria-label="Event or action"
              value={
                wanted.action === null
                  ? { type: 'event', event: wanted.event }
                  : { type: 'action', id: wanted.action, name: search.action_name ?? `Action ${wanted.action}` }
              }
              onChange={(entity) =>
                change(
                  entity.type === 'event'
                    ? { event: entity.event ?? undefined, action: undefined, action_name: undefined }
                    : { event: undefined, action: entity.id, action_name: entity.name },
                )
              }
            />
          </div>
          <DateRangePicker
            value={range}
            onChange={({ date_from, date_to }) =>
              change({ date_from: date_from ?? 'all', date_to: date_to ?? undefined })
            }
          />
          <Switch
            label="Leave out internal and test users"
            checked={wanted.withoutTests}
            onChange={(on) => change({ without_tests: on === team.test_account_filters_default_checked ? undefined : on })}
          />
          <ColumnsButton
            teamId={team.id}
            columns={columns}
            onChange={(next) => {
              setOwnColumns(next)
              try {
                localStorage.setItem(COLUMNS_KEY, JSON.stringify(next))
              } catch {
                // They are in the address too.
              }
              change({ columns: next })
            }}
          />
        </div>
        <PropertyFilterEditor teamId={team.id} filters={filters} onChange={changeFilters} />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        {problem && !rows ? (
          <ErrorState title={problem.title} error={new Error(problem.detail)} {...(problem.canRetry && { onRetry: reload })} />
        ) : (
          <DataTable
            label="Events"
            columns={shown}
            rows={rows}
            rowKey={({ uuid }) => uuid}
            height="calc(100dvh - 20rem)"
            selectedKey={open?.uuid ?? null}
            sort={{ column: wanted.sort ?? 'time', descending: !wanted.ascending }}
            onSortChange={({ column, descending }) => {
              const sort = column === 'time' ? undefined : column
              // The newest first is what people want of the time, and A to Z of everything else.
              const isNew = sort !== search.sort
              const ascending = isNew ? sort !== undefined : !descending
              change({ sort, ascending: ascending || undefined })
            }}
            rowLink={(row) => ({
              to: '/project/$teamId/activity/explore',
              params: { teamId: team.id },
              search: { ...search, open: toKey(row) },
            })}
            more={more}
            empty={
              <EmptyState
                icon={<ListTree size={20} aria-hidden />}
                title="No events found"
                action={
                  <LinkButton to="/project/$teamId/settings/install" params={{ teamId: team.id }}>
                    How to send events
                  </LinkButton>
                }
              >
                Nothing fits these filters. Try a longer time range.
              </EmptyState>
            }
          />
        )}
      </div>
      <EventDetails
        teamId={team.id}
        timezone={team.timezone}
        eventKey={open}
        onClose={() => change({ open: undefined }, true)}
        onFilter={(filter) => changeFilters([...filters, filter])}
      />
    </>
  )
}

function Cell({ value, isName }: { value: unknown; isName: boolean }) {
  const text = toText(value)
  if (text === '') return <span className="text-muted">–</span>
  return (
    <span title={text} className={isName ? 'font-medium' : undefined}>
      {text}
    </span>
  )
}

function ExportButton({ teamId, filters, columns }: { teamId: number; filters: EventFilters; columns: readonly string[] }) {
  const [running, setRunning] = useState<AbortController | null>(null)
  useEffect(() => () => running?.abort(), [running])
  const start = async (format: 'csv' | 'json') => {
    const abort = new AbortController()
    setRunning(abort)
    try {
      // The events themselves are only in JSON of use.
      const select = format === 'csv' ? ['uuid', 'timestamp', ...columns] : ['*']
      const { rows, hasMore } = await fetchExport(teamId, filters, select, abort.signal)
      if (format === 'csv') {
        saveCsv('Events', select.map(titleOf), rows.map((row) => row.map((value) => (typeof value === 'object' ? toText(value) : value))))
      } else saveJson('Events', rows.map(([event]) => event))
      if (hasMore) toast.success(`The first ${EXPORT_ROWS.toLocaleString('en')} events`, 'For the others, export a shorter time range.')
    } catch (error) {
      if (!abort.signal.aborted) toast.error('Could not export', explainQueryError(error as Error).detail)
    }
    setRunning((now) => (now === abort ? null : now))
  }
  return (
    <>
      {running && <Button onClick={() => running.abort()}>Stop export</Button>}
      <Menu
        align="end"
        trigger={
          <Button icon={<Download size={14} aria-hidden />} disabled={running !== null}>
            Export
          </Button>
        }
      >
        <MenuItem onSelect={() => void start('csv')}>CSV with these columns</MenuItem>
        <MenuItem onSelect={() => void start('json')}>JSON with all properties</MenuItem>
      </Menu>
    </>
  )
}
