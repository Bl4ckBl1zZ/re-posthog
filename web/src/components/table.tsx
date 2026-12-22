import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, ChevronsUpDown } from 'lucide-react'
import { type ReactNode, useMemo, useRef, useState } from 'react'

import { cx } from '@/lib/cx'
import { useIsPhone } from '@/lib/use-phone'

import { Banner } from './banner'
import { Button } from './button'
import { EmptyState, ErrorState, Skeleton } from './states'

export interface Column<Row> {
  id: string
  header: string
  cell: (row: Row) => ReactNode
  /** Makes the column sortable. Missing values always go last. */
  sortValue?: (row: Row) => string | number | null | undefined
  /** Numbers go right. */
  align?: 'left' | 'right'
  /** CSS width. Needed for each column of a virtual table. */
  width?: string
  /** On phones it moves below the first column, where there is no room for it. Not for virtual tables. */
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

function HeaderCell<Row>({
  column,
  sort,
  onSort,
}: {
  column: Column<Row>
  sort: Sort | undefined
  onSort: (sort: Sort) => void
}) {
  const active = sort?.column === column.id ? sort : undefined
  const Icon = !active ? ChevronsUpDown : active.descending ? ArrowDown : ArrowUp
  const content = column.hideHeader ? <span className="sr-only">{column.header}</span> : column.header
  return (
    <th
      scope="col"
      aria-sort={active ? (active.descending ? 'descending' : 'ascending') : undefined}
      style={{ width: column.width }}
      className={cx(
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

export function DataTable<Row>({
  label,
  columns: allColumns,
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
}: DataTableProps<Row>) {
  const isPhone = useIsPhone()
  const below = isPhone ? allColumns.filter((column) => column.belowOnPhone) : []
  const columns = isPhone ? allColumns.filter((column) => !column.belowOnPhone) : allColumns
  const [ownSort, setOwnSort] = useState(defaultSort)
  const sort = onSortChange ? controlledSort : ownSort
  const sorted = useMemo(
    () => (rows && !onSortChange ? sortRows(rows, allColumns, ownSort) : rows),
    [rows, allColumns, ownSort, onSortChange],
  )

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
        aria-rowindex={isVirtual ? index + 2 : undefined}
        data-selected={key === selectedKey || undefined}
        className="hover:bg-sunken/60 data-selected:bg-accent-soft"
      >
        {columns.map((column, position) => (
          <td
            key={column.id}
            style={isVirtual ? { height: ROW_HEIGHT } : undefined}
            className={cx(
              'px-3 align-middle',
              isVirtual ? 'truncate' : 'py-1.5',
              column.align === 'right' && 'text-right tabular-nums',
            )}
          >
            {column.cell(row)}
            {position === 0 && below.length > 0 && (
              <dl className="mt-0.5 flex flex-col gap-0.5 text-xs">
                {below.map((extra) => (
                  <div key={extra.id} className="flex items-baseline gap-1.5">
                    <dt className="text-muted">{extra.header}</dt>
                    <dd>{extra.cell(row)}</dd>
                  </div>
                ))}
              </dl>
            )}
          </td>
        ))}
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
        aria-label={label}
        aria-rowcount={isVirtual && sorted ? sorted.length + 1 : undefined}
        className={cx('w-full border-separate border-spacing-0 [&_td]:border-b [&_td]:border-line [&_tr:last-child_td]:border-b-0 [&_td:first-child]:pl-4 [&_td:last-child]:pr-4 [&_th:first-child]:pl-4 [&_th:last-child]:pr-4', isVirtual && 'table-fixed')}
      >
        <thead className={cx(isVirtual && 'sticky top-0 z-10')}>
          <tr aria-rowindex={isVirtual ? 1 : undefined}>
            {columns.map((column) => (
              <HeaderCell
                key={column.id}
                column={column}
                sort={sort}
                onSort={(next) => (onSortChange ? onSortChange(next) : setOwnSort(next))}
              />
            ))}
          </tr>
        </thead>
        <tbody>
          {!sorted &&
            Array.from({ length: 5 }, (_, row) => (
              <tr key={row}>
                {columns.map((column) => (
                  <td key={column.id} className="h-8 px-3">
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
  return stale ? (
    <>
      {stale}
      {table}
    </>
  ) : (
    table
  )
}
