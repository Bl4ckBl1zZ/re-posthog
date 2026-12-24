import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, ChevronsUpDown, Ellipsis } from 'lucide-react'
import { Link, type LinkProps } from '@tanstack/react-router'
import { type CSSProperties, Fragment, type KeyboardEvent, type MouseEvent, type ReactNode, useMemo, useRef, useState } from 'react'

import type { MoreRows } from '@/api/pages'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'
import { useIsPhone } from '@/lib/use-phone'

import { AutoLoad } from './auto-load'
import { Banner } from './banner'
import { Button, IconButton } from './button'
import { Menu, type MenuEntry, MenuItems } from './menu'
import { Select } from './select'
import { EmptyState, ErrorState, Skeleton } from './states'
import { PickBox } from './switch'
import { type ColumnChoice, ColumnsButton, ResizeHandle, useColumnChoice } from './table-columns'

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

/** A column that the table makes itself, for boxes, arrows and menus. */
interface OwnColumn<Row> extends Column<Row> {
  isOwn?: true
  /** In the place of the name of the column. */
  head?: ReactNode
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
  /** Loads the next page as soon as the end of the list is in sight. */
  autoLoad?: boolean
  /** What can be done with one row, in a menu at its end. No entries, no menu. */
  rowMenu?: (row: Row) => readonly MenuEntry[]
  /** More about a row, below it. An arrow in front opens and closes it. `null` for a row without more. */
  expand?: (row: Row) => ReactNode
  /** Clicks on a row, but not on what can be pressed in it. For a page of its own use `rowLink`. */
  onRowClick?: (row: Row) => void
  /** Boxes in front of the rows. The keys are those of `rowKey`, as text. */
  selection?: { selected: Set<string>; onChange: (selected: Set<string>) => void }
  /** Lets people choose, order and resize the columns. */
  columnChoice?: ColumnChoice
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
    template: beside.map((_, index) => (index === main ? 'minmax(9rem, 1fr)' : 'auto')).join(' '),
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
  width,
  onResize,
}: {
  column: OwnColumn<Row>
  /** Below another column on a phone: each cell shows the name of the column itself. */
  isMoved: boolean
  role: 'columnheader' | undefined
  sort: Sort | undefined
  onSort: (sort: Sort) => void
  /** In pixels, if someone has changed it. */
  width: number | undefined
  onResize: ((width: number | undefined) => void) | undefined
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
  const content = column.head ?? (column.hideHeader ? <span className="sr-only">{column.header}</span> : column.header)
  return (
    <th
      scope="col"
      role={role}
      aria-sort={active ? (active.descending ? 'descending' : 'ascending') : undefined}
      // On phones it fills its place in the grid.
      style={width !== undefined ? fixedWidth(width) : role ? undefined : { width: column.width }}
      className={cx(
        role && 'flex items-center',
        'relative h-8 border-b border-line bg-surface px-2 text-xs font-bold tracking-[0.03125rem] whitespace-nowrap text-muted uppercase',
        column.align === 'right' ? 'text-right' : 'text-left',
      )}
    >
      {column.sortValue ? (
        <button
          type="button"
          onClick={() => onSort({ column: column.id, descending: active ? !active.descending : false })}
          className={cx(
            column.align === 'right' && 'flex-row-reverse',
            // A button does not take over the case of its text.
            'uppercase',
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
      {onResize && !column.isOwn && <ResizeHandle onResize={onResize} />}
    </th>
  )
}

const fixedWidth = (width: number): CSSProperties => ({ width, minWidth: width, maxWidth: width })

/** Whether a click in a row was meant for something in it. */
const isOnControl = (target: EventTarget, row: Element) => {
  const control = target instanceof Element ? target.closest('a, button, input, select, textarea, label, [role=checkbox], [role=menuitem]') : null
  // A menu of a row is not inside of it, but React passes its clicks on.
  return target instanceof Node && (!row.contains(target) || (control !== null && row.contains(control)))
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
  rowLink,
  more,
  autoLoad = false,
  rowMenu,
  expand,
  onRowClick,
  selection,
  columnChoice,
}: DataTableProps<Row>) {
  const isPhone = useIsPhone()
  const { columns: chosenColumns, widths, shown, setShown, setWidth } = useColumnChoice(allColumns, columnChoice)
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set())
  /** The box that was pressed last: with Shift, all from there on follow. */
  const lastPicked = useRef<string | null>(null)
  const keyOf = (row: Row) => String(rowKey(row))
  const toggleExpanded = (key: string) => {
    const next = new Set(expanded)
    if (!next.delete(key)) next.add(key)
    setExpanded(next)
  }
  const pick = (row: Row, checked: boolean, withShift: boolean) => {
    if (!selection || !sorted) return
    const key = keyOf(row)
    const keys = sorted.map(keyOf)
    const [to, from] = [keys.indexOf(key), lastPicked.current === null ? -1 : keys.indexOf(lastPicked.current)]
    const next = new Set(selection.selected)
    const range = withShift && from !== -1 ? keys.slice(Math.min(from, to), Math.max(from, to) + 1) : [key]
    for (const one of range) {
      if (checked) next.add(one)
      else next.delete(one)
    }
    lastPicked.current = key
    selection.onChange(next)
  }

  const own: { before: OwnColumn<Row>[]; after: OwnColumn<Row>[] } = { before: [], after: [] }
  if (expand) {
    own.before.push({
      id: ' expand',
      isOwn: true,
      header: 'Details',
      hideHeader: true,
      width: '2rem',
      cell: (row) => {
        if (!expand(row)) return null
        const isOpen = expanded.has(keyOf(row))
        return (
          <IconButton
            size="sm"
            label={isOpen ? 'Hide details' : 'Show details'}
            aria-expanded={isOpen}
            icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
            onClick={() => toggleExpanded(keyOf(row))}
          />
        )
      },
    })
  }
  if (selection) {
    const keys = (rows ?? []).map(keyOf)
    const count = keys.filter((key) => selection.selected.has(key)).length
    const isAll = keys.length > 0 && count === keys.length
    own.before.push({
      id: ' select',
      isOwn: true,
      header: 'Select',
      hideHeader: true,
      width: '2rem',
      head: (
        <PickBox
          label={isAll ? 'Deselect all rows' : 'Select all rows'}
          checked={isAll}
          some={count > 0}
          onChange={() => {
            const next = new Set(selection.selected)
            for (const key of keys) {
              if (isAll) next.delete(key)
              else next.add(key)
            }
            lastPicked.current = null
            selection.onChange(next)
          }}
        />
      ),
      cell: (row) => <PickBox label="Select this row" checked={selection.selected.has(keyOf(row))} onChange={(checked, withShift) => pick(row, checked, withShift)} />,
    })
  }
  if (rowMenu) {
    own.after.push({
      id: ' menu',
      isOwn: true,
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      // The button and the space around it. Tables of a fixed layout cut what is wider, and draw dots for it.
      width: '3.125rem',
      cell: (row) => {
        const items = rowMenu(row)
        if (!items.some(Boolean)) return null
        return (
          <Menu align="end" trigger={<IconButton size="sm" label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
            <MenuItems items={items} />
          </Menu>
        )
      },
    })
  }
  const columns: readonly OwnColumn<Row>[] = [...own.before, ...chosenColumns, ...own.after]
  const linkColumn = chosenColumns[0]?.id
  const phone = isPhone && columns.some((column) => column.belowOnPhone) ? phoneLayout(columns) : undefined
  const role = <Role extends string>(name: Role) => (phone ? name : undefined)
  const [ownSort, setOwnSort] = useState(defaultSort)
  const sort = onSortChange ? controlledSort : ownSort
  const sorted = useMemo(
    () => (rows && !onSortChange ? sortRows(rows, allColumns, ownSort) : rows),
    [rows, allColumns, ownSort, onSortChange],
  )

  const onSort =
    onSortChange ??
    ((next: Sort) => {
      // Up, down, and then as it was. On a phone the order has a button of its own.
      const isThird = ownSort?.column === next.column && ownSort.descending && !next.descending && !isPhone && defaultSort?.column !== next.column
      setOwnSort(isThird ? defaultSort : next)
    })

  const scroller = useRef<HTMLDivElement>(null)
  // Rows that open have different heights.
  const isVirtual = height !== undefined && !expand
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
    const details = expand && expanded.has(String(key)) ? expand(row) : null
    const main = (
      <tr
        key={key}
        role={role('row')}
        aria-rowindex={isVirtual ? index + 2 : undefined}
        data-selected={key === selectedKey || selection?.selected.has(String(key)) || undefined}
        {...(onRowClick && {
          tabIndex: 0,
          onClick: (event: MouseEvent<HTMLTableRowElement>) => {
            // Marking text ends with a click as well.
            if (!isOnControl(event.target, event.currentTarget) && !window.getSelection()?.toString()) onRowClick(row)
          },
          onKeyDown: (event: KeyboardEvent<HTMLTableRowElement>) => {
            if (event.key !== 'Enter' || event.target !== event.currentTarget) return
            event.preventDefault()
            onRowClick(row)
          },
        })}
        className={cx(
          phone && `${SUBGRID} border-b border-line py-1.5 last:border-b-0`,
          // The link lies over the whole row, and what can be pressed in other cells over the link.
          rowLink && 'relative [&_td:not([data-link])_:is(a,button)]:relative [&_td:not([data-link])_:is(a,button)]:z-1',
          onRowClick && 'cursor-pointer outline-offset-[-2px]',
          'hover:bg-sunken/60 data-selected:bg-accent-soft',
        )}
      >
        {columns.map((column) => {
          const isMoved = phone && column.belowOnPhone
          const isLink = rowLink !== undefined && column.id === linkColumn
          const width = widths[column.id]
          return (
            <td
              key={column.id}
              role={role('cell')}
              data-label={isMoved ? column.header : undefined}
              data-link={isLink || undefined}
              style={{ ...column.cellStyle?.(row), ...(width !== undefined && !phone && fixedWidth(width)), ...(phone ? phone.place(column) : isVirtual && { height: ROW_HEIGHT }) }}
              className={cx(
                'px-2 align-middle',
                isVirtual || (width !== undefined && !phone) ? 'truncate' : null,
                !isVirtual && !phone && 'py-[0.3125rem]',
                phone && 'min-w-0 self-center',
                // The label is drawn by CSS, so that a cell without content is empty and goes out of sight.
                isMoved &&
                  "flex items-baseline gap-1.5 pt-0.5 text-xs wrap-anywhere before:shrink-0 before:text-muted before:content-[attr(data-label)/''] empty:sr-only",
                isMoved && phone.isFirst && 'pl-4',
                column.align === 'right' && 'text-right tabular-nums',
              )}
            >
              {isLink ? (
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
    if (!details) return main
    return (
      <Fragment key={key}>
        {main}
        <tr role={role('row')} className={cx('bg-page', phone && SUBGRID)}>
          <td role={role('cell')} colSpan={columns.length} className={cx('p-0!', phone && 'col-span-full')}>
            {details}
          </td>
        </tr>
      </Fragment>
    )
  }
  // Inside of a table that scrolls itself, the end is in sight only when someone has come to it.
  const end = more && rows && autoLoad ? <AutoLoad more={more} count={rows.length} /> : null

  const table = (
    <div
      ref={scroller}
      // Positioned, or hidden labels in cells would widen the page. Scrolls sideways on small screens, so the keyboard must reach it.
      tabIndex={0}
      // No region: the section around it often has the same name, and a page with several tables would have many.
      role="group"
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
                width={phone ? undefined : widths[column.id]}
                onResize={setWidth && !phone ? (width) => setWidth(column.id, width) : undefined}
              />
            ))}
          </tr>
        </thead>
        <tbody role={role('rowgroup')} className={cx(phone && SUBGRID)}>
          {!sorted &&
            Array.from({ length: 5 }, (_, row) => (
              <tr key={row} role={role('row')} className={cx(phone && SUBGRID)}>
                {columns.map((column) => (
                  <td key={column.id} role={role('cell')} style={phone?.place(column)} className="h-8 px-2">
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
      {height !== undefined && end}
    </div>
  )
  return (
    <>
      {stale}
      {setShown && (
        <div className="flex justify-end border-b border-line px-2 py-1.5">
          <ColumnsButton columns={allColumns} shown={shown} onChange={setShown} />
        </div>
      )}
      {phone && <PhoneSort columns={columns} sort={sort} onSort={onSort} />}
      {table}
      {height === undefined && end}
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
