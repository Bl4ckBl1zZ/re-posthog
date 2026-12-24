import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, Pin, PinOff } from 'lucide-react'
import { type CSSProperties, Fragment, type PointerEvent, type ReactNode, useMemo, useRef, useState } from 'react'

import { formatValue } from '@/charts'
import { IconButton } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { Dialog } from '@/components/dialog'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'

import { isTag, SqlCell } from './cell'
import { isNumeric, isTime, type Rows, toLabel } from './chart-data'
import { copyOf } from './copy'
import { cellColors, formatCell, records, type Rule, settingsOf, type TableLook } from './looks'

const ROW_HEIGHT = 33
const [NARROWEST, WIDEST] = [80, 400]
const EXPANDER = 40

/** What kind a ClickHouse type is, in the words of PostHog. */
export function typeName(type: string): string {
  const inner = type.replace(/^LowCardinality\((.*)\)$/, '$1').replace(/^Nullable\((.*)\)$/, '$1')
  if (/^U?Int/.test(inner)) return 'INTEGER'
  if (/^Float/.test(inner)) return 'FLOAT'
  if (inner.startsWith('Decimal')) return 'DECIMAL'
  if (inner.startsWith('DateTime')) return 'DATETIME'
  if (inner.startsWith('Date')) return 'DATE'
  if (inner.startsWith('Bool')) return 'BOOLEAN'
  if (/^(Array|Tuple|Map)/.test(inner)) return inner.replace(/\(.*/, '').toUpperCase()
  return /String|Enum/.test(inner) ? 'STRING' : inner.replace(/\(.*/, '').toUpperCase()
}

interface GridColumn {
  id: string
  /** The column of the result. `null`: the names of the columns, in a table that is turned round. */
  at: number | null
  name: string
  header: string
  type: string
  isRight: boolean
}

interface Sort {
  id: string
  descending: boolean
}

const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' })
const isEmpty = (value: unknown) => value === null || value === undefined

/** Missing values always go last. */
function compare(a: unknown, b: unknown, descending: boolean): number {
  if (isEmpty(a) || isEmpty(b)) return Number(isEmpty(a)) - Number(isEmpty(b))
  const order = typeof a === 'number' && typeof b === 'number' ? a - b : collator.compare(toLabel(a), toLabel(b))
  return descending ? -order : order
}

const lengthOf = (value: unknown) => (isTag(value) ? 16 : toLabel(value).length)

/** A width for the heading and the first values. Names in a proportional font take about 7.5 pixels a letter. */
const widthFor = (header: string, values: readonly unknown[]) =>
  Math.round(Math.min(WIDEST, Math.max(NARROWEST, header.length * 7.5 + 64, ...values.map((value) => lengthOf(value) * 7.5 + 26))))

interface GridProps {
  label: string
  data: Rows
  look: TableLook
  /** Changes the look, such as the columns that stay in view. */
  onLook?: ((look: TableLook) => void) | undefined
  /** Only what is visible is in the page. It scrolls in the place it is in. */
  isVirtual?: boolean
  /** Each row can be opened. */
  canOpen?: boolean
  wrap?: boolean
  empty?: ReactNode
}

/** The rows of a query. */
export function Grid({ label, data, look, onLook, isVirtual = false, canOpen = false, wrap = false, empty = <EmptyState title="No rows" /> }: GridProps) {
  const { columns, types, rows } = data
  const isTurned = look.transpose === true
  const [sort, setSort] = useState<Sort | null>(null)
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set())
  const [widths, setWidths] = useState<Record<string, number>>({})
  const [shown, setShown] = useState<{ name: string; value: unknown } | null>(null)
  const rules = useMemo(() => records<Rule>(look.conditionalFormatting), [look.conditionalFormatting])
  const pinned = useMemo(() => (Array.isArray(look.pinnedColumns) ? look.pinnedColumns : []), [look.pinnedColumns])

  const headerOf = (at: number) => {
    const label = settingsOf(look, columns[at]!)?.display?.label
    return typeof label === 'string' && label !== '' ? label : columns[at]!
  }
  const all: GridColumn[] = isTurned
    ? [
        { id: 'names', at: null, name: 'Column', header: 'Column', type: '', isRight: false },
        ...rows.map((_, index) => ({ id: `row ${index}`, at: index, name: String(index + 1), header: String(index + 1), type: '', isRight: false })),
      ]
    : // Two columns can have the same name.
      columns.map((name, at) => ({ id: `${at}`, at, name, header: headerOf(at), type: types[at] ?? '', isRight: isNumeric(types[at]) }))
  const isPinned = ({ at, name }: GridColumn) => (isTurned ? at === null : pinned.includes(name))
  const ordered = [...all.filter(isPinned), ...all.filter((column) => !isPinned(column))]

  /** A row that is drawn: of the result, or a column of it when the table is turned. */
  const order = useMemo(() => {
    const indexes = Array.from({ length: isTurned ? columns.length : rows.length }, (_, index) => index)
    if (!sort || isTurned) return indexes
    const at = Number(sort.id)
    return indexes.sort((a, b) => compare(rows[a]![at], rows[b]![at], sort.descending))
  }, [sort, isTurned, rows, columns.length])

  const sampled = useMemo(() => {
    const some = rows.slice(0, 50)
    return isTurned ? [] : columns.map((name, at) => widthFor(name, some.map((row) => row[at])))
  }, [rows, columns, isTurned])
  const widthOf = ({ id, at, header }: GridColumn) =>
    widths[id] ?? (isTurned ? (at === null ? widthFor('', columns) : 180) : Math.max(sampled[at!] ?? NARROWEST, widthFor(header, [])))

  const scroller = useRef<HTMLDivElement>(null)
  const virtualizer = useVirtualizer({
    count: isVirtual ? order.length : 0,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => order[index] ?? index,
  })

  if (rows.length === 0) return empty

  const total = ordered.reduce((sum, column) => sum + widthOf(column), canOpen ? EXPANDER : 0)
  /** Where a column that stays in view begins. */
  const lefts = new Map<string, number>()
  let left = canOpen ? EXPANDER : 0
  for (const column of ordered.filter(isPinned)) {
    lefts.set(column.id, left)
    left += widthOf(column)
  }
  const stay = (id: string): CSSProperties | undefined => (lefts.has(id) ? { position: 'sticky', left: lefts.get(id), zIndex: 1 } : undefined)

  const press = (id: string) => setSort(sort?.id !== id ? { id, descending: false } : sort.descending ? null : { id, descending: true })
  const pin = (name: string) => onLook?.({ ...look, pinnedColumns: pinned.includes(name) ? pinned.filter((one) => one !== name) : [...pinned, name] })
  const resize = (column: GridColumn) => (event: PointerEvent<HTMLElement>) => {
    event.preventDefault()
    const [start, before, handle] = [event.clientX, widthOf(column), event.currentTarget]
    handle.setPointerCapture(event.pointerId)
    const move = ({ clientX }: globalThis.PointerEvent) => setWidths((now) => ({ ...now, [column.id]: Math.max(NARROWEST, before + clientX - start) }))
    const end = () => {
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }

  const cellOf = (row: number, column: GridColumn) => {
    if (column.at === null) return <td key={column.id} style={stay(column.id)} className="truncate bg-surface px-3 font-medium" title={columns[row]}>{headerOf(row)}</td>
    const [source, line] = isTurned ? [row, column.at] : [column.at, row]
    const [name, value] = [columns[source]!, rows[line]?.[source]]
    const text = formatCell(value, settingsOf(look, name)?.formatting, formatValue)
    const colors = cellColors(rules, name, value, types[source] ?? '')
    const isObject = typeof value === 'object' && value !== null && !isTag(value)
    return (
      <td
        key={column.id}
        style={{ ...stay(column.id), ...colors }}
        onContextMenu={(event) => {
          // With Shift there is the menu of the browser, and for a link in a cell always.
          if (event.shiftKey || (event.target as Element).closest('a')) return
          event.preventDefault()
          copyText(copyOf(value)).then(
            () => toast.success('Copied value to clipboard'),
            () => toast.error('Could not copy'),
          )
        }}
        className={cx('px-3', wrap ? 'py-1.5 align-top whitespace-pre-wrap wrap-anywhere' : 'truncate', !colors && lefts.has(column.id) && 'bg-surface', column.isRight && 'text-right tabular-nums')}
      >
        {text !== null ? (
          <span>{text}</span>
        ) : isObject ? (
          <button type="button" title="Show all of it" onClick={() => setShown({ name, value })} className={cx('max-w-full rounded-sm text-left hover:text-accent', !wrap && 'truncate')}>
            {toLabel(value)}
          </button>
        ) : (
          <SqlCell value={value} />
        )}
      </td>
    )
  }

  const rowOf = (index: number, isMeasured: boolean) => {
    const row = order[index]!
    const isOpen = open.has(row)
    return (
      <tbody key={row} data-index={index} ref={isMeasured ? virtualizer.measureElement : undefined}>
        <tr aria-rowindex={isMeasured ? index + 2 : undefined} style={{ height: ROW_HEIGHT }} className="group/row hover:bg-sunken/60">
          {canOpen && (
            <td className="sticky left-0 z-1 bg-surface px-1">
              {!isTurned && (
                <IconButton
                  size="sm"
                  label={`${isOpen ? 'Close' : 'Open'} row ${row + 1}`}
                  aria-expanded={isOpen}
                  icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
                  onClick={() => {
                    const next = new Set(open)
                    if (!next.delete(row)) next.add(row)
                    setOpen(next)
                  }}
                />
              )}
            </td>
          )}
          {ordered.map((column) => cellOf(row, column))}
        </tr>
        {isOpen && !isTurned && (
          <tr>
            <td colSpan={ordered.length + 1} className="bg-page p-3">
              <RowDetails data={data} row={row} />
            </td>
          </tr>
        )}
      </tbody>
    )
  }

  const visible = virtualizer.getVirtualItems()
  const before = visible[0]?.start ?? 0
  const after = virtualizer.getTotalSize() - (visible.at(-1)?.end ?? 0)
  return (
    <>
      <div ref={scroller} role="region" aria-label={label} tabIndex={0} className={cx('relative overflow-auto rounded-[inherit] outline-offset-[-2px]', isVirtual && 'h-full')}>
        <table
          aria-label={label}
          aria-rowcount={isVirtual ? order.length + 1 : undefined}
          style={{ width: `max(100%, ${total}px)` }}
          className="table-fixed border-separate border-spacing-0 [&_td]:border-b [&_td]:border-line"
        >
          <colgroup>
            {canOpen && <col style={{ width: EXPANDER }} />}
            {ordered.map((column) => (
              <col key={column.id} style={{ width: widthOf(column) }} />
            ))}
          </colgroup>
          <thead className={cx(isVirtual && 'sticky top-0 z-10')}>
            <tr aria-rowindex={isVirtual ? 1 : undefined}>
              {canOpen && (
                <th scope="col" className="sticky left-0 z-2 border-b border-line bg-surface">
                  <span className="sr-only">Open row</span>
                </th>
              )}
              {ordered.map((column) => {
                const active = sort?.id === column.id ? sort : null
                const Arrow = active?.descending ? ArrowDown : ArrowUp
                const isIn = isPinned(column)
                const name = <span className="truncate">{column.header}</span>
                return (
                  <th
                    key={column.id}
                    scope="col"
                    aria-sort={active ? (active.descending ? 'descending' : 'ascending') : undefined}
                    title={column.type ? `${column.name}: ${typeName(column.type)}` : column.name}
                    style={{ position: 'relative', ...stay(column.id), ...(isIn && { zIndex: 2 }) }}
                    className={cx('group/head h-8 border-b border-line bg-surface px-3 text-xs font-medium text-muted', column.isRight ? 'text-right' : 'text-left')}
                  >
                    <span className={cx('flex min-w-0 items-center gap-1', column.isRight && 'flex-row-reverse')}>
                      {isTurned ? (
                        name
                      ) : (
                        <button type="button" onClick={() => press(column.id)} className={cx('flex min-w-0 items-center gap-1 rounded-sm hover:text-text', active && 'text-text')}>
                          {name}
                          {active && <Arrow size={12} aria-hidden className="shrink-0" />}
                        </button>
                      )}
                      {onLook && !isTurned && (
                        <button
                          type="button"
                          aria-label={`${isIn ? 'Unpin' : 'Pin'} column ${column.header}`}
                          title={isIn ? 'Unpin column' : 'Pin column'}
                          onClick={() => pin(column.name)}
                          className={cx('shrink-0 rounded-sm p-0.5 hover:text-text', !isIn && 'opacity-0 group-hover/head:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100')}
                        >
                          {isIn ? <PinOff size={12} aria-hidden /> : <Pin size={12} aria-hidden />}
                        </button>
                      )}
                    </span>
                    <span aria-hidden onPointerDown={resize(column)} onDoubleClick={() => setWidths(({ [column.id]: _, ...rest }) => rest)} className="absolute inset-y-0 right-0 w-1.5 cursor-col-resize touch-none hover:bg-accent" />
                  </th>
                )
              })}
            </tr>
          </thead>
          {isVirtual ? (
            <>
              {before > 0 && (
                <tbody aria-hidden>
                  <tr style={{ height: before }} />
                </tbody>
              )}
              {visible.map(({ index }) => (order[index] === undefined ? null : rowOf(index, true)))}
              {after > 0 && (
                <tbody aria-hidden>
                  <tr style={{ height: after }} />
                </tbody>
              )}
            </>
          ) : (
            order.map((_, index) => rowOf(index, false))
          )}
        </table>
      </div>
      <Dialog open={shown !== null} onOpenChange={(isOpen) => !isOpen && setShown(null)} title={shown?.name ?? ''} size="lg">
        <CodeBlock code={pretty(shown?.value)} label={`Value of ${shown?.name ?? ''}`} />
      </Dialog>
    </>
  )
}

/** Lists, objects and JSON text over several lines. */
function pretty(value: unknown): string {
  if (typeof value !== 'string') return JSON.stringify(value ?? null, null, 2)
  if (!/^\s*[[{]/.test(value)) return value
  try {
    // Large numbers would be rounded: leave a text that has any as it is.
    return /\d{16}/.test(value) ? value : JSON.stringify(JSON.parse(value), null, 2)
  } catch {
    return value
  }
}

/** All values of one row, one below the other. */
function RowDetails({ data: { columns, types, rows }, row }: { data: Rows; row: number }) {
  const [isRaw, setRaw] = useState(false)
  const values = rows[row] ?? []
  return (
    // It stays in view when a wide table is scrolled sideways.
    <div role="group" aria-label={`Row ${row + 1}`} className="sticky left-3 w-[min(56rem,calc(100vw-3rem))] rounded-md border border-line bg-surface">
      <div className="flex items-center justify-between gap-3 border-b border-line px-3 py-1.5">
        <span className="font-medium">Row Details</span>
        <Switch label="Raw JSON" checked={isRaw} onChange={setRaw} />
      </div>
      <dl className="grid grid-cols-[minmax(6rem,auto)_minmax(0,1fr)_auto]">
        {columns.map((name, at) => (
          <Fragment key={at}>
            <dt className="border-b border-line px-3 py-1.5 font-medium wrap-anywhere">
              {name}
              <span className="block text-xs font-normal text-muted">{typeName(types[at] ?? '')}</span>
            </dt>
            <dd className="col-span-1 border-b border-line px-3 py-1.5 font-mono text-xs whitespace-pre-wrap wrap-anywhere">
              {isRaw ? copyOf(values[at]) : isTime(types[at]) ? toLabel(values[at]) : pretty(values[at])}
            </dd>
            <dd className="border-b border-line p-1">
              <CopyButton text={copyOf(values[at])} label={`Copy ${name}`} />
            </dd>
          </Fragment>
        ))}
      </dl>
    </div>
  )
}
