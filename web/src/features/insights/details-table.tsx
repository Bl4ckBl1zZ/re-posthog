import { ArrowDown, ArrowUp, ChevronsUpDown, Pin, PinOff } from 'lucide-react'
import { type ReactNode, use, useLayoutEffect, useRef, useState } from 'react'

import { ChartCaution, saveTable, type TableData } from '@/charts'
import { Button } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { cx } from '@/lib/cx'

export interface DetailColumn<Row> {
  id: string
  /** For screen readers, files, and as the head if there is no `head`. */
  name: string
  head?: ReactNode
  /** Columns next to each other with the same group have one more head above them. */
  group?: string | undefined
  cell: (row: Row) => ReactNode
  /** What is sorted and written into a file. Without it, the column has neither. */
  value?: ((row: Row) => string | number | null) | undefined
  /** In a file, if it is not `value`. */
  text?: ((row: Row) => string) | undefined
  align?: 'right' | undefined
  canPin?: boolean | undefined
}

/** A column, with `-` for the largest first. */
export type DetailOrder = string | undefined

interface DetailsTableProps<Row> {
  label: string
  columns: readonly DetailColumn<Row>[]
  rows: readonly Row[]
  rowKey: (row: Row) => string
  /** A bar of this colour at the start of the row. */
  ribbon?: ((row: Row) => string | undefined) | undefined
  order: DetailOrder
  onOrder: (order: DetailOrder) => void
  /** Beside the first column. */
  pinned?: readonly string[]
  onPin?: (columns: string[]) => void
  isFaded?: ((row: Row) => boolean) | undefined
  /** A last column, such as the way to more of them. */
  more?: ReactNode
}

const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' })
/** More rows only come when somebody asks, as each can have a hundred cells. */
const ROWS = 100

export function sortDetails<Row>(rows: readonly Row[], columns: readonly DetailColumn<Row>[], order: DetailOrder): Row[] {
  const value = columns.find(({ id }) => id === order?.replace(/^-/, ''))?.value
  if (!order || !value) return [...rows]
  const direction = order.startsWith('-') ? -1 : 1
  return rows.toSorted((left, right) => {
    const [a, b] = [value(left), value(right)]
    // Missing values stay last in both directions.
    if (a === null || b === null) return Number(a === null) - Number(b === null)
    return direction * (typeof a === 'number' && typeof b === 'number' ? a - b : collator.compare(String(a), String(b)))
  })
}

export function detailsData<Row>(rows: readonly Row[], columns: readonly DetailColumn<Row>[], order: DetailOrder): TableData {
  const written = columns.filter(({ value }) => value !== undefined)
  return {
    columns: written.map(({ name, group }) => (group ? `${group}: ${name}` : name)),
    rows: sortDetails(rows, columns, order).map((row) =>
      written.map(({ value, text }) => {
        const raw = value!(row)
        return { raw, text: text?.(row) ?? (raw === null ? '' : String(raw)) }
      }),
    ),
  }
}

/** Every number of a result. The first column stays while the rest scrolls. */
export function DetailsTable<Row>({ label, columns: given, rows, rowKey, ribbon, order, onOrder, pinned = [], onPin, isFaded, more }: DetailsTableProps<Row>) {
  const [shown, setShown] = useState(ROWS)
  const head = useRef<HTMLTableRowElement>(null)
  const [edges, setEdges] = useState<number[]>([])
  const [first, ...others] = given
  const columns = [...(first ? [first] : []), ...others.filter(({ id }) => pinned.includes(id)), ...others.filter(({ id }) => !pinned.includes(id))]
  const fixed = 1 + columns.filter(({ id }) => pinned.includes(id)).length
  // Pinned columns stand beside each other, so each has to know how wide those before it are.
  // Widths change with every text, so it looks after each render, and draws again only when one is different.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(() => {
    let edge = 0
    const next = [...(head.current?.children ?? [])].slice(0, fixed).map((cell) => {
      const at = edge
      edge += (cell as HTMLElement).offsetWidth
      return at
    })
    setEdges((before) => (before.join() === next.join() ? before : next))
  })
  const isDown = order?.startsWith('-') === true
  const sorted = order?.replace(/^-/, '')
  const place = (index: number) => (index < fixed ? { style: { left: edges[index] ?? 0 } } : {})
  const list = sortDetails(rows, columns, order)
  const groups: { name: string | undefined; span: number }[] = []
  for (const { group } of columns) {
    const last = groups.at(-1)
    if (last && last.name === group) last.span++
    else groups.push({ name: group, span: 1 })
  }
  const hasGroups = groups.some(({ name }) => name !== undefined)
  return (
    <>
      <div className="overflow-x-auto" tabIndex={0} role="group" aria-label={label}>
        <table className="w-full border-separate border-spacing-0 text-sm tabular-nums" aria-label={label}>
          <thead>
            {hasGroups && (
              <tr>
                {groups.map(({ name, span }, index) => {
                  const look = cx('border-line px-3 pt-2 text-left font-medium', index > 0 && 'border-l')
                  if (name === undefined) return <td key={index} colSpan={span} className={look} />
                  return (
                    <th key={index} scope="colgroup" colSpan={span} className={look}>
                      {name}
                    </th>
                  )
                })}
              </tr>
            )}
            <tr ref={head}>
              {columns.map((column, index) => {
                const { id, name, head: own, align, value, group, canPin } = column
                const isSorted = sorted === id
                const text = own ?? name
                // Largest first, then the smallest, then as the server gave them.
                const next = !isSorted ? `-${id}` : isDown ? id : undefined
                return (
                  <th
                    key={id}
                    scope="col"
                    aria-sort={!isSorted ? undefined : isDown ? 'descending' : 'ascending'}
                    {...place(index)}
                    className={cx(
                      'border-b border-line bg-surface px-3 py-2 align-bottom text-xs font-medium whitespace-nowrap text-muted',
                      align === 'right' ? 'text-right' : 'text-left',
                      index < fixed && 'sticky z-2',
                      index > 0 && group !== columns[index - 1]?.group && 'border-l',
                    )}
                  >
                    <span className={cx('inline-flex items-end gap-1', align === 'right' && 'flex-row-reverse')}>
                      {typeof text === 'string' ? <span>{text}</span> : text}
                      {value && (
                        <button type="button" aria-label={`Sort by ${group ? `${group}: ` : ''}${name}`} onClick={() => onOrder(next)} className={cx('rounded-sm hover:text-text', isSorted && 'text-text')}>
                          {!isSorted ? <ChevronsUpDown size={12} aria-hidden /> : isDown ? <ArrowDown size={12} aria-hidden /> : <ArrowUp size={12} aria-hidden />}
                        </button>
                      )}
                      {canPin && onPin && (
                        <button
                          type="button"
                          aria-label={pinned.includes(id) ? `Unpin column ${name}` : `Pin column ${name}`}
                          title={pinned.includes(id) ? 'Unpin column' : 'Pin column'}
                          onClick={() => onPin(pinned.includes(id) ? pinned.filter((other) => other !== id) : [...pinned, id])}
                          className="rounded-sm hover:text-text"
                        >
                          {pinned.includes(id) ? <PinOff size={12} aria-hidden /> : <Pin size={12} aria-hidden />}
                        </button>
                      )}
                    </span>
                  </th>
                )
              })}
              {more && <th className="border-b border-line px-3 py-2">{more}</th>}
            </tr>
          </thead>
          <tbody>
            {list.slice(0, shown).map((row) => (
              <tr key={rowKey(row)} className={cx('group', isFaded?.(row) && 'text-muted')}>
                {columns.map(({ id, cell, align, group }, index) => {
                  const className = cx(
                    'border-b border-line px-3 py-1.5 group-last:border-b-0',
                    align === 'right' ? 'text-right whitespace-nowrap' : 'text-left',
                    index < fixed && 'sticky z-1 bg-surface',
                    index > 0 && group !== columns[index - 1]?.group && 'border-l',
                  )
                  if (index > 0) {
                    return (
                      <td key={id} className={className} {...place(index)}>
                        {cell(row)}
                      </td>
                    )
                  }
                  const color = ribbon?.(row)
                  return (
                    <th key={id} scope="row" {...place(index)} className={cx(className, 'max-w-80 font-normal')}>
                      {color && <span aria-hidden className="absolute inset-y-0 left-0 w-1" style={{ background: color }} />}
                      {cell(row)}
                    </th>
                  )
                })}
                {more && <td className="border-b border-line group-last:border-b-0" />}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {list.length > shown && (
        <div className="p-2">
          <Button size="sm" onClick={() => setShown(shown + ROWS)}>
            Show more ({list.length - shown} rows left)
          </Button>
        </div>
      )}
    </>
  )
}

/** A number that opens the people behind it. */
export function NumberButton({ children, onClick, label }: { children: ReactNode; onClick?: (() => void) | undefined; label: string }) {
  if (!onClick) return children
  return (
    <button type="button" aria-label={label} onClick={onClick} className="rounded-sm underline decoration-dotted underline-offset-2 hover:text-accent">
      {children}
    </button>
  )
}

/** The card below the chart, with files of the table. */
export function DetailsCard({ title, data, children }: { title: string; data: () => TableData; children: ReactNode }) {
  const caution = use(ChartCaution)
  const save = (format: 'csv' | 'xlsx') => saveTable(format, title, data(), caution)
  return (
    <section aria-label="Detailed results" className="min-w-0">
      <div className="mb-3 flex items-center justify-between gap-2">
        <h2 className="text-lg font-semibold">Detailed results</h2>
        <Menu align="end" trigger={<Button>Export</Button>}>
          <MenuItem onSelect={() => save('csv')}>CSV</MenuItem>
          <MenuItem onSelect={() => save('xlsx')}>XLSX</MenuItem>
        </Menu>
      </div>
      <div className="min-w-0 overflow-hidden rounded-lg border border-line bg-surface">{children}</div>
    </section>
  )
}
