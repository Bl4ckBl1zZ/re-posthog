import { Columns3, RefreshCw } from 'lucide-react'
import { type ReactNode, useRef, useState } from 'react'

import type { Pages } from '@/api/pages'
import { type QueryAnswer, type QueryNode, type QuerySpec, useQueryRun } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import type { MenuEntry } from '@/components/menu'
import type { PropertyFilter } from '@/components/property-filter'
import type { TaxonomicGroup } from '@/components/taxonomic-picker'
import { Filterable, TimeCell, ValueCell } from '@/features/events/cells'
import { isTime, type Order, useColumnMenus } from '@/features/events/column-menu'
import { ColumnsDialog } from '@/features/events/columns-dialog'
import { DataGrid, type GridColumn } from '@/features/events/data-grid'
import { readOrder } from '@/features/events/event-search'
import { codeOf, propertyIn } from '@/features/events/explore'
import { ExportMenu } from '@/features/events/export-menu'
import type { ColumnKind } from '@/features/events/kinds'
import { TableTools, useFilterKey } from '@/features/events/tools'
import { type ReadyView, ViewPicker } from '@/features/events/view-picker'
import type { ViewContext, ViewState } from '@/features/events/views'
import { formatNumber, plural } from '@/lib/format'
import { useSearchText } from '@/lib/search-text'

import type { PeopleSearch } from './search'

/** Values that the list itself does not have, for some of its rows. The first column of the answer is the id. */
export interface Lookup {
  /** Codes of the columns, in the order of the answer. */
  codes: string[]
  node: QueryNode
}

/** What a list of persons and one of groups have their own way for. */
export interface PeopleSource<Row> {
  noun: string
  /** Several of them. */
  nouns: string
  idOf: (row: Row) => string
  /** `undefined` for a column that has to be looked up. */
  valueOf: (row: Row, code: string) => unknown
  /** At most two queries. */
  lookUp: (codes: string[], ids: string[]) => Lookup[]
  /** All rows of the list for a file, up to a limit. */
  fetchAll: (signal: AbortSignal) => Promise<{ rows: Row[]; hasMore: boolean }>
  /** Everything about a row, for a file with all columns. */
  toObject: (row: Row) => Record<string, unknown>
}

interface PeopleTableProps<Row> {
  label: string
  context: ViewContext
  kind: ColumnKind
  source: PeopleSource<Row>
  pages: Pages<Row>
  search: PeopleSearch
  onChange: (change: Partial<PeopleSearch>) => void
  defaults: readonly string[]
  /** What the list is sorted by if nothing is chosen. */
  usual: Order
  /** Of the search box. */
  placeholder: string
  filterGroups: TaxonomicGroup[]
  /** Of properties, in the filters that a click on a value makes. */
  toFilter: (key: string, value: string | number | boolean) => PropertyFilter
  /** Of all, if it is known. */
  count?: number | undefined
  ready?: readonly ReadyView[]
  /** Cells that are more than their value. */
  renderCell?: (row: Row, code: string) => ReactNode | undefined
  rowMenu?: (row: Row) => readonly MenuEntry[]
  rowActions?: (row: Row) => ReactNode
  lead?: { header: ReactNode; cell: (row: Row) => ReactNode } | undefined
  /** Buttons in the row with the export. */
  extra?: ReactNode
  exports?: readonly MenuEntry[]
  /** Stands above the table, such as what can be done with the rows that are ticked. */
  above?: ReactNode
  empty: ReactNode
}

const EVERYTHING = 'everything'

/** The list of persons or groups, with columns, order, filters and views that people choose. */
export function PeopleTable<Row>({
  label,
  context,
  kind,
  source,
  pages,
  search,
  onChange,
  defaults,
  usual,
  placeholder,
  filterGroups,
  toFilter,
  count,
  ready = [],
  renderCell,
  rowMenu,
  rowActions,
  lead,
  extra,
  exports = [],
  above,
  empty,
}: PeopleTableProps<Row>) {
  const { team } = useCurrentProject()
  const [isConfiguring, setConfiguring] = useState(false)
  const bar = useRef<HTMLDivElement>(null)
  useFilterKey(bar)
  const [text, setText] = useSearchText(search.q, (q) => onChange({ q }))
  const columns = search.columns ?? [...defaults]
  const filters = search.filters ?? []
  const { rows, error, refetch, more } = pages

  const isLookedUp = (row: Row | undefined, column: string) => row !== undefined && source.valueOf(row, codeOf(column)) === undefined
  const wanted = columns.filter((column) => isLookedUp(rows?.[0], column)).map(codeOf)
  const ids = wanted.length > 0 ? (rows ?? []).map(source.idOf) : []
  const lookups = ids.length > 0 ? source.lookUp(wanted, ids) : []
  // Always two hooks, with nothing to do for most lists.
  const first = useQueryRun<unknown[][]>(team.id, specOf(lookups[0]))
  const second = useQueryRun<unknown[][]>(team.id, specOf(lookups[1]))
  const found = new Map<string, Map<string, unknown>>()
  collect(found, lookups[0], first.data?.results)
  collect(found, lookups[1], second.data?.results)
  const lookupError = first.error ?? second.error
  const valueOf = (row: Row, code: string, from = found) => {
    const own = source.valueOf(row, code)
    return own === undefined ? from.get(source.idOf(row))?.get(code) : own
  }

  const order: Order = { column: search.sort ?? null, ascending: search.ascending ?? false }
  const setOrder = ({ column, ascending }: Order) => ({ sort: column === null ? undefined : codeOf(column), ascending: (column !== null && ascending) || undefined })
  const menus = useColumnMenus({
    name: context,
    teamId: team.id,
    kind,
    columns,
    order,
    usual,
    canSort: (column) => !NOT_SORTED.includes(codeOf(column)),
    onChange: ({ columns: next, order: by }) => onChange({ ...(next && { columns: next }), ...(by && setOrder(by)) }),
  })
  const addFilter = (filter: PropertyFilter) => onChange({ filters: [...filters, filter] })
  const shown = columns.map((column): GridColumn<Row> => {
    const code = codeOf(column)
    return {
      id: column,
      title: kind.titleOf(column),
      code,
      width: code === 'id' || code === 'key' ? 280 : isTime(code) ? 160 : 240,
      menu: menus.menuOf(column),
      order: menus.orderOf(column),
      cell: (row) => {
        const special = renderCell?.(row, code)
        if (special !== undefined) return special
        const value = valueOf(row, code)
        if (isTime(code)) return <TimeCell value={value} zone={team.timezone} isAbsolute={menus.isAbsolute} />
        const property = propertyIn(code)
        const content = <ValueCell value={value} property={property?.key} />
        if (property?.kind !== 'event' || value === '' || !['string', 'number', 'boolean'].includes(typeof value)) return content
        return <Filterable onFilter={() => addFilter(toFilter(property.key, value as string | number | boolean))}>{content}</Filterable>
      },
    }
  })

  const state: ViewState = {
    columns,
    filters: { ...(search.q !== undefined && { q: search.q }), ...(filters.length > 0 && { filters }) },
    order_by: order.column === null ? null : [`${order.column} ${order.ascending ? 'ASC' : 'DESC'}`],
  }
  const applyView = (view: ViewState, id: string | undefined) => {
    const { q, filters: kept } = view.filters
    onChange({
      q: typeof q === 'string' && q !== '' ? q : undefined,
      filters: Array.isArray(kept) && kept.length > 0 ? (kept as PropertyFilter[]) : undefined,
      columns: view.columns,
      ...setOrder(readOrder(view.order_by) ?? { column: null, ascending: false }),
      view: id,
    })
  }
  const isNarrow = search.q !== undefined || filters.length > 0

  const fetchRows = async (some: readonly string[], signal: AbortSignal) => {
    const all = await source.fetchAll(signal)
    if (some[0] === EVERYTHING) return { rows: all.rows.map((row) => [row]), hasMore: all.hasMore }
    const codes = some.map(codeOf)
    const missing = codes.filter((code) => isLookedUp(all.rows[0], code))
    const looked = new Map<string, Map<string, unknown>>()
    for (let start = 0; missing.length > 0 && start < all.rows.length; start += LOOKED_UP) {
      const part = all.rows.slice(start, start + LOOKED_UP).map(source.idOf)
      for (const lookup of source.lookUp(missing, part)) {
        const answer = await request<QueryAnswer<unknown[][]>>('POST', environmentPath(team.id, 'query/'), { body: { query: lookup.node }, signal })
        collect(looked, lookup, answer.results)
      }
    }
    return { rows: all.rows.map((row) => codes.map((code) => valueOf(row, code, looked) ?? null)), hasMore: all.hasMore }
  }
  return (
    <>
      <TableTools
        filters={
          <div ref={bar} className="contents">
            <FilterBar teamId={team.id} groups={filterGroups} {...(kind.accept && { accept: kind.accept })} filters={filters} onChange={(next) => onChange({ filters: next.length > 0 ? next : undefined })}>
              <div className="w-full sm:w-72">
                <Input type="search" aria-label={`Search ${source.nouns}`} placeholder={placeholder} value={text} onValueChange={setText} />
              </div>
              <ViewPicker teamId={team.id} context={context} state={state} viewId={search.view} ready={ready} onPick={applyView} />
            </FilterBar>
          </div>
        }
        tools={
          <>
            <Button icon={<RefreshCw size={14} aria-hidden />} onClick={refetch}>
              Reload
            </Button>
            {rows && (
              <span className="text-xs text-muted tabular-nums">
                {!isNarrow && count !== undefined && count >= rows.length ? `${formatNumber(count)} ${count === 1 ? source.noun : source.nouns}` : `${plural(rows.length, source.noun, source.nouns)}${more.hasMore ? ' or more' : ''}`}
              </span>
            )}
          </>
        }
        toolsEnd={
          <>
            {extra}
            <Button icon={<Columns3 size={14} aria-hidden />} onClick={() => setConfiguring(true)}>
              Configure columns
            </Button>
            <ExportMenu
              title={label}
              columns={columns}
              titleOf={kind.titleOf}
              loaded={rows?.map((row) => columns.map((column) => valueOf(row, codeOf(column)) ?? null))}
              fetchRows={fetchRows}
              all={[EVERYTHING]}
              toObject={([row]) => source.toObject(row as Row)}
              extra={exports}
            />
          </>
        }
      />
      {lookupError && (
        <div className="mb-3">
          <Banner tone="warning">Some columns could not be calculated: {lookupError.message}</Banner>
        </div>
      )}
      {above}
      <DataGrid
        label={label}
        name={context}
        noun={source.noun}
        nouns={source.nouns}
        columns={shown}
        rows={rows}
        rowKey={source.idOf}
        error={error}
        onRetry={refetch}
        pinned={menus.pinned}
        lead={lead}
        {...(rowMenu && { rowMenu })}
        {...(rowActions && { rowActions })}
        more={more}
        empty={empty}
      />
      {menus.dialog}
      <ColumnsDialog
        teamId={team.id}
        kind={kind}
        open={isConfiguring}
        onClose={() => setConfiguring(false)}
        columns={columns}
        defaults={defaults}
        onSave={(next) => {
          const isSortGone = search.sort !== undefined && !next.some((column) => codeOf(column) === search.sort)
          onChange({ columns: next, ...(isSortGone && { sort: undefined, ascending: undefined }) })
        }}
      />
    </>
  )
}

/** Rows whose other values are looked up in one query. */
const LOOKED_UP = 1000
/** They are in other tables, so the list cannot be sorted by them. */
const NOT_SORTED = ['last_seen', 'distinct_id', 'distinct_ids']

const specOf = (lookup: Lookup | undefined): QuerySpec | null => (lookup ? { query: lookup.node } : null)

function collect(into: Map<string, Map<string, unknown>>, lookup: Lookup | undefined, results: unknown[][] | undefined) {
  if (!lookup || !results) return
  for (const [id, ...values] of results) {
    const key = String(id)
    const row = into.get(key) ?? new Map<string, unknown>()
    lookup.codes.forEach((code, index) => row.set(code, values[index] ?? null))
    into.set(key, row)
  }
}
