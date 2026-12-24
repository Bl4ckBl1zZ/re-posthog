import { type ReactNode, useMemo, useState } from 'react'
import { cell } from './core/csv'
import { formatValue } from './core/format'
import { heat } from './core/heat'
import type { ChartProps, ValueFormat } from './types'
import { Frame } from './ui/Frame'

export interface HeatColumn {
  label: string
  format?: ValueFormat
  /** Leave the colours out, for totals next to their parts. */
  plain?: boolean
}

export interface HeatRow {
  label: string
  /** Before the label. */
  icon?: ReactNode
  values: readonly (number | null)[]
  /** Leave the colours out, for totals below their parts. */
  plain?: boolean
}

export interface HeatTableProps extends ChartProps {
  /** Heading of the first column. */
  name: string
  columns: readonly HeatColumn[]
  rows: readonly HeatRow[]
  /** What a colour is relative to. Default the whole table. Use `column` for unlike measures. */
  scale?: 'table' | 'column' | 'row'
  /** Sort by clicking a heading. Default true. */
  sortable?: boolean
  onCellClick?: (cell: { row: number; column: number; value: number | null }) => void
}

const PAGE = 100

export function HeatTable({
  name,
  columns,
  rows,
  scale = 'table',
  sortable = true,
  onCellClick,
  ...chart
}: HeatTableProps) {
  const { locale } = chart
  const [sort, setSort] = useState<{ column: number; down: boolean } | null>(null)
  const [shown, setShown] = useState(PAGE)
  const order = useMemo(() => {
    const indexes = [...rows.keys()]
    if (!sort) return indexes
    const direction = sort.down ? -1 : 1
    return indexes.sort((a, b) => {
      if (sort.column < 0) return direction * rows[a]!.label.localeCompare(rows[b]!.label, locale)
      const [left, right] = [rows[a]!.values[sort.column] ?? null, rows[b]!.values[sort.column] ?? null]
      // Missing values stay last in both directions.
      if (left === null || right === null) return Number(left === null) - Number(right === null)
      return direction * (left - right)
    })
  }, [rows, sort, locale])
  const range = useMemo(() => {
    const limits = (values: (number | null | undefined)[]) =>
      values.reduce<[number, number]>(
        ([min, max], value) => (typeof value === 'number' ? [Math.min(min, value), Math.max(max, value)] : [min, max]),
        [Infinity, -Infinity],
      )
    const coloured = (row: HeatRow) => (row.plain ? [] : row.values.filter((_, column) => !columns[column]?.plain))
    if (scale === 'row') {
      const byRow = rows.map((row) => limits(coloured(row)))
      return (row: number) => byRow[row]!
    }
    if (scale === 'column') {
      const byColumn = columns.map((_, column) => limits(rows.filter((row) => !row.plain).map(({ values }) => values[column])))
      return (_: number, column: number) => byColumn[column]!
    }
    const all = limits(rows.flatMap(coloured))
    return () => all
  }, [rows, columns, scale])

  const heading = (label: string, column: number) => {
    const active = sort?.column === column
    const next = () => setSort(active && !sort.down ? null : { column, down: !active })
    return (
      <th key={column} scope="col" aria-sort={!active ? undefined : sort.down ? 'descending' : 'ascending'}>
        {sortable ? (
          <button type="button" onClick={next}>
            {label}
            {active && <span aria-hidden="true">{sort.down ? ' ↓' : ' ↑'}</span>}
          </button>
        ) : (
          label
        )}
      </th>
    )
  }
  return (
    <Frame
      chart={chart}
      isTable
      scrolls
      empty={!rows.length || !columns.length}
      table={() => ({
        columns: [name, ...columns.map(({ label }) => label)],
        rows: order.map((row) => [
          cell(rows[row]!.label),
          ...columns.map(({ format }, column) => {
            const value = rows[row]!.values[column] ?? null
            return cell(value, formatValue(value, format, { locale }))
          }),
        ]),
      })}
    >
      {() => (
        <>
          <table className="chart-table chart-heat" aria-label={chart.title}>
            <thead>
              <tr>
                {heading(name, -1)}
                {columns.map(({ label }, column) => heading(label, column))}
              </tr>
            </thead>
            <tbody>
              {order.slice(0, shown).map((row) => (
                <tr key={row}>
                  <th scope="row" title={rows[row]!.label}>
                    <span className="chart-clip">
                      {rows[row]!.icon}
                      {rows[row]!.label}
                    </span>
                  </th>
                  {columns.map(({ format, plain }, column) => {
                    const value = rows[row]!.values[column] ?? null
                    const text = formatValue(value, format, { locale })
                    return (
                      <td key={column} style={plain || rows[row]!.plain ? undefined : heat(value, ...range(row, column))}>
                        {onCellClick && value !== null ? (
                          <button type="button" title="Show persons" onClick={() => onCellClick({ row, column, value })}>
                            {text}
                          </button>
                        ) : (
                          text
                        )}
                      </td>
                    )
                  })}
                </tr>
              ))}
            </tbody>
          </table>
          {order.length > shown && (
            <button type="button" onClick={() => setShown(shown + PAGE)}>
              Show more ({order.length - shown} rows left)
            </button>
          )}
        </>
      )}
    </Frame>
  )
}
