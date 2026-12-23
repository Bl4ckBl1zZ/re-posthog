import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, ChevronsUpDown } from 'lucide-react'
import { Link, type LinkProps } from '@tanstack/react-router'
import { type CSSProperties, type ReactNode, useMemo, useRef, useState } from 'react'

import type { MoreRows } from '@/api/pages'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'
import { useIsPhone } from '@/lib/use-phone'

import { Banner } from './banner'
import { Button, IconButton } from './button'
import { Select } from './select'
import { EmptyState, ErrorState, Skeleton } from './states'

export interface Column<Row> {
  id: string
  header: string
  cell: (row: Row) => ReactNode
  /** Makes the column sortable. Missing values always go last. */
  sortValue?: (row: Row) => string | number | null | undefined
  /** Numbers go right. */
  align?: 'left' | 'right'
  /** Colours of a cell that come from its value. */
  cellStyle?: (row: Row) => CSSProperties | undefined
  /** CSS width. Needed for each column of a virtual table. */
  width?: string
  /** On phones it moves below the first column with a name. It stays a cell of its own. Not for virtual tables. */
  belowOnPhone?: boolean
  /** Keeps the header for screen readers only, for columns of buttons. */
  hideHeader?: boolean
}

export interface Sort {
  column: string
  descending: boolean
}

interface DataTableProps<Row> {
  /** Says what the table holds. Read by screen readers. */
  label: string
  columns: readonly Column<Row>[]
  /** `undefined` while loading. */
  rows: readonly Row[] | undefined
  rowKey: (row: Row) => string | number
  error?: Error | null
  onRetry?: () => void
  empty?: ReactNode
  /** The order at the start. The table sorts by itself. */
  defaultSort?: Sort
  /** With `onSortChange`, the server sorts and the rows are shown as they come. */
  sort?: Sort | undefined
  onSortChange?: (sort: Sort) => void
  /**
   * CSS height. Turns on virtual rows: only what is visible is in the page, all rows have
   * the same height and cells do not wrap. Use it from about 200 rows.
   */
  height?: string
  /** Marks one row, for example the one that is open next to the table. */
  selectedKey?: string | number | null
  /**
   * Makes the whole row a link, which opens in a new tab like any other. Write it with `linkOptions`,
   * which checks the address. The first column must not have links or buttons.
   */
  rowLink?: (row: Row) => Pick<LinkProps, 'to' | 'params' | 'search'>
  /** The rest of a list that comes in pages: `more` of `usePages`. The server sorts these. */
  more?: MoreRows
}

const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' })
const ROW_HEIGHT = 33

function sortRows<Row>(rows: readonly Row[], columns: readonly Column<Row>[], sort: Sort | undefined) {
  const value = columns.find((column) => column.id === sort?.column)?.sortValue
  if (!sort || !value) return rows
  const direction = sort.descending ? -1 : 1
  return rows.toSorted((left, right) => {
    const a = value(left)
    const b = value(right)
    if (a === null || a === undefined) return b === null || b === undefined ? 0 : 1
    if (b === null || b === undefined) return -1
    const order = typeof a === 'number' && typeof b === 'number' ? a - b : collator.compare(String(a), String(b))
    return order * direction
  })
}

/**
 * Places the cells of a table on phones: the columns that moved are below the first one with a name, the others
 * go over the full height of the row. A table with another `display` loses its roles in some
 * browsers, so each part of it gets its role back by hand.
 */
function phoneLayout<Row>(columns: readonly Column<Row>[]) {
  const beside = columns.filter((column) => !column.belowOnPhone)
  const below = columns.filter((column) => column.belowOnPhone)
  // Boxes to tick come before it, and are too narrow for anything below them.
  const main = Math.max(0, beside.findIndex((column) => !column.hideHeader))
  return {
    isFirst: main === 0,
    template: beside.map((_, index) => (index === main ? 'minmax(0, 1fr)' : 'auto')).join(' '),
    place: (column: Column<Row>) => {
      if (column.belowOnPhone) return { gridColumn: main + 1, gridRow: below.indexOf(column) + 2 }
      const position = beside.indexOf(column) + 1
      return { gridColumn: position, gridRow: position === main + 1 ? 1 : `1 / span ${below.length + 1}` }
    },
  }
}

const SUBGRID = 'col-span-full grid grid-cols-subgrid'

function HeaderCell<Row>({
  column,
  isMoved,
  role,
  sort,
  onSort,
}: {
  column: Column<Row>
  /** Below another column on a phone: each cell shows the name of the column itself. */
  isMoved: boolean
  role: 'columnheader' | undefined
  sort: Sort | undefined
  onSort: (sort: Sort) => void
}) {
  const active = sort?.column === column.id ? sort : undefined
  const Icon = !active ? ChevronsUpDown : active.descending ? ArrowDown : ArrowUp
  if (isMoved) {
    return (
      <th scope="col" role={role} className="sr-only">
        {column.header}
      </th>
    )
  }
  const content = column.hideHeader ? <span className="sr-only">{column.header}</span> : column.header
  return (
    <th
      scope="col"
      role={role}
      aria-sort={active ? (active.descending ? 'descending' : 'ascending') : undefined}
      style={{ width: column.width }}
      className={cx(
        role && 'flex items-center',
        'h-8 border-b border-line bg-surface px-3 text-xs font-medium whitespace-nowrap text-muted',
        column.align === 'right' ? 'text-right' : 'text-left',
      )}
    >
      {column.sortValue ? (
        <button
          type="button"
          onClick={() => onSort({ column: column.id, descending: active ? !active.descending : false })}
          className={cx(
            column.align === 'right' && 'flex-row-reverse',
            'group -mx-1 inline-flex h-6 items-center gap-1 rounded-sm px-1 hover:text-text',
            active && 'text-text',
          )}
        >
          {content}
          <Icon
            size={12}
            aria-hidden
            className={cx(!active && 'opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100')}
          />
        </button>
      ) : (
        content
      )}
    </th>
  )
}

/** On phones, columns that moved have no header to press. */
function PhoneSort<Row>({
  columns,
  sort,
  onSort,
}: {
  columns: readonly Column<Row>[]
  sort: Sort | undefined
  onSort: (sort: Sort) => void
}) {
  const sortable = columns.filter((column) => column.sortValue)
  if (!sortable.some((column) => column.belowOnPhone)) return null
  const descending = sort?.descending ?? false
  return (
    <div className="flex items-center gap-2 border-b border-line px-4 py-2">
      <span aria-hidden className="text-xs text-muted">
        Sort by
      </span>
      <Select
        aria-label="Sort by"
        placeholder="Choose"
        inline
        options={sortable.map(({ id, header }) => ({ value: id, label: header }))}
        {...(sort && { value: sort.column })}
        onChange={(column) => onSort({ column, descending })}
      />
      {sort && (
        <IconButton
          label={descending ? 'Descending. Sort ascending' : 'Ascending. Sort descending'}
          icon={descending ? <ArrowDown size={16} aria-hidden /> : <ArrowUp size={16} aria-hidden />}
          onClick={() => onSort({ column: sort.column, descending: !descending })}
        />
      )}
    </div>
  )
}

export function DataTable<Row>({
  label,
  columns,
  rows,
  rowKey,
  error = null,
  onRetry,
  empty = <EmptyState title="Nothing here yet" />,
  defaultSort,
  sort: controlledSort,
  onSortChange,
  height,
  selectedKey = null,
  rowLink,
  more,
}: DataTableProps<Row>) {
  const isPhone = useIsPhone()
  const phone = isPhone && columns.some((column) => column.belowOnPhone) ? phoneLayout(columns) : undefined
  const role = <Role extends string>(name: Role) => (phone ? name : undefined)
  const [ownSort, setOwnSort] = useState(defaultSort)
  const sort = onSortChange ? controlledSort : ownSort
  const sorted = useMemo(
    () => (rows && !onSortChange ? sortRows(rows, columns, ownSort) : rows),
    [rows, columns, ownSort, onSortChange],
  )

  const onSort = onSortChange ?? setOwnSort

  const scroller = useRef<HTMLDivElement>(null)
  const isVirtual = height !== undefined
  const virtualizer = useVirtualizer({
    count: isVirtual ? (sorted?.length ?? 0) : 0,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => {
      const row = sorted?.[index]
      return row === undefined ? index : rowKey(row)
    },
  })

  if (error && !rows) return <ErrorState error={error} {...(onRetry && { onRetry })} />
  // The rows are from before. Say so, or people take them for current.
  const stale = error && (
    <div className="p-3">
      <Banner tone="warning">
        <span className="flex flex-wrap items-center gap-2">
          Could not refresh: {error.message}
          {onRetry && (
            <Button size="sm" onClick={onRetry}>
              Try again
            </Button>
          )}
        </span>
      </Banner>
    </div>
  )
  if (sorted?.length === 0) {
    return (
      <>
        {stale}
        {empty}
      </>
    )
  }

  const visible = virtualizer.getVirtualItems()
  const before = visible[0]?.start ?? 0
  const after = virtualizer.getTotalSize() - (visible.at(-1)?.end ?? 0)

  const renderRow = (row: Row, index: number) => {
    const key = rowKey(row)
    return (
      <tr
        key={key}
        role={role('row')}
        aria-rowindex={isVirtual ? index + 2 : undefined}
        data-selected={key === selectedKey || undefined}
        className={cx(
          phone && `${SUBGRID} border-b border-line py-1.5 last:border-b-0`,
          // The link lies over the whole row, and what can be pressed in other cells over the link.
          rowLink && 'relative [&_td:not(:first-child)_:is(a,button)]:relative [&_td:not(:first-child)_:is(a,button)]:z-1',
          'hover:bg-sunken/60 data-selected:bg-accent-soft',
        )}
      >
        {columns.map((column, position) => {
          const isMoved = phone && column.belowOnPhone
          return (
            <td
              key={column.id}
              role={role('cell')}
              data-label={isMoved ? column.header : undefined}
              style={{ ...column.cellStyle?.(row), ...(phone ? phone.place(column) : isVirtual && { height: ROW_HEIGHT }) }}
              className={cx(
                'px-3 align-middle',
                isVirtual ? 'truncate' : !phone && 'py-1.5',
                phone && 'min-w-0 self-center',
                // The label is drawn by CSS, so that a cell without content is empty and goes out of sight.
                isMoved &&
                  "flex items-baseline gap-1.5 pt-0.5 text-xs wrap-anywhere before:shrink-0 before:text-muted before:content-[attr(data-label)/''] empty:sr-only",
                isMoved && phone.isFirst && 'pl-4',
                column.align === 'right' && 'text-right tabular-nums',
              )}
            >
              {position === 0 && rowLink ? (
                <Link {...rowLink(row)} className="font-medium after:absolute after:inset-0 focus-visible:after:outline-2 focus-visible:after:-outline-offset-2 focus-visible:after:outline-accent">
                  {column.cell(row)}
                </Link>
              ) : (
                column.cell(row)
              )}
            </td>
          )
        })}
      </tr>
    )
  }

  const table = (
    <div
      ref={scroller}
      // Positioned, or hidden labels in cells would widen the page. Scrolls sideways on small screens, so the keyboard must reach it.
      tabIndex={0}
      role="region"
      aria-label={label}
      aria-busy={!sorted}
      style={{ height }}
      className="relative overflow-auto rounded-[inherit] outline-offset-[-2px]"
    >
      <table
        role={role('table')}
        aria-label={label}
        aria-rowcount={isVirtual && sorted ? sorted.length + 1 : undefined}
        style={{ gridTemplateColumns: phone?.template }}
        className={cx(
          'w-full [&_td:first-child]:pl-4 [&_td:last-child]:pr-4 [&_th:first-child]:pl-4 [&_th:last-child]:pr-4',
          phone
            ? 'grid'
            : 'border-separate border-spacing-0 [&_td]:border-b [&_td]:border-line [&_tr:last-child_td]:border-b-0',
          isVirtual && 'table-fixed',
        )}
      >
        <thead role={role('rowgroup')} className={cx(isVirtual && 'sticky top-0 z-10', phone && SUBGRID)}>
          <tr role={role('row')} aria-rowindex={isVirtual ? 1 : undefined} className={cx(phone && SUBGRID)}>
            {columns.map((column) => (
              <HeaderCell
                key={column.id}
                column={column}
                isMoved={!!phone && !!column.belowOnPhone}
                role={role('columnheader')}
                sort={sort}
                onSort={onSort}
              />
            ))}
          </tr>
        </thead>
        <tbody role={role('rowgroup')} className={cx(phone && SUBGRID)}>
          {!sorted &&
            Array.from({ length: 5 }, (_, row) => (
              <tr key={row} role={role('row')} className={cx(phone && SUBGRID)}>
                {columns.map((column) => (
                  <td key={column.id} role={role('cell')} style={phone?.place(column)} className="h-8 px-3">
                    <Skeleton className="h-3 w-2/3" />
                  </td>
                ))}
              </tr>
            ))}
          {sorted && !isVirtual && sorted.map(renderRow)}
          {sorted && isVirtual && (
            <>
              {before > 0 && <tr aria-hidden style={{ height: before }} />}
              {visible.map((item) => {
                const row = sorted[item.index]
                return row === undefined ? null : renderRow(row, item.index)
              })}
              {after > 0 && <tr aria-hidden style={{ height: after }} />}
            </>
          )}
        </tbody>
      </table>
    </div>
  )
  return (
    <>
      {stale}
      {phone && <PhoneSort columns={columns} sort={sort} onSort={onSort} />}
      {table}
      {more && rows && <MoreRowsBar more={more} count={rows.length} />}
    </>
  )
}

function MoreRowsBar({ more, count }: { more: MoreRows; count: number }) {
  return (
    <div className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-2 text-xs text-muted">
      <span role="status">
        {more.hasMore ? `The first ${plural(count, 'row')}` : count === 1 ? '1 row' : `All ${plural(count, 'row')}`}
      </span>
      {more.error && <span className="text-danger">{more.error.message}</span>}
      {more.hasMore && (
        <Button size="sm" onClick={more.load} loading={more.isLoading}>
          {more.error ? 'Try again' : 'Load more'}
        </Button>
      )}
    </div>
  )
}
