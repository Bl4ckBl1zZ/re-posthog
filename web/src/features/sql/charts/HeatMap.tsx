import { ArrowDown, ArrowUp } from 'lucide-react'
import { useMemo, useState } from 'react'

import { type ChartProps, formatValue, type ValueFormat } from '@/charts'
import { cell } from '@/charts/core/csv'
import { Frame } from '@/charts/ui/Frame'

import type { Rows } from '../chart-data'
import type { HeatSettings } from '../looks'
import { heatColor, heatOf, ROW_LABELS, stopsOf } from './data'
import { Message, Notes } from './parts'

type Sort = { column: string; order: 'asc' | 'desc' }

/** A number for each pair of two texts, as a table with colours. A click on a heading sorts the rows. */
export function HeatMap({ data, settings, format, ...chart }: ChartProps & { data: Rows; settings: HeatSettings; format: ValueFormat }) {
  const [sort, setSort] = useState<Sort | null>()
  const map = useMemo(() => heatOf(data, settings, sort), [data, settings, sort])
  const stops = useMemo(() => (typeof map === 'string' ? [] : stopsOf(settings, map.least, map.most)), [map, settings])
  if (typeof map === 'string') return <Message>{map}</Message>
  const { x, y, cells } = map
  const current: Sort | null = sort === undefined ? (settings.sortColumn ? { column: settings.sortColumn, order: settings.sortOrder ?? 'asc' } : null) : sort
  const text = (value: number | null | undefined) => (value === null || value === undefined ? (settings.nullValue ?? '') : formatValue(value, format))
  const corner = [settings.yAxisLabel, settings.xAxisLabel].filter(Boolean).join(' / ')
  // Names go up first and values down, and a third click takes the order away.
  const press = (column: string) => {
    const first = column === ROW_LABELS ? 'asc' : 'desc'
    const second = first === 'asc' ? 'desc' : 'asc'
    setSort(current?.column !== column ? { column, order: first } : current.order === first ? { column, order: second } : null)
  }
  const heading = (column: string, label: string, className: string) => {
    const order = current?.column === column ? current.order : undefined
    const Arrow = order === 'desc' ? ArrowDown : ArrowUp
    return (
      <th key={column} scope="col" aria-sort={order && (order === 'asc' ? 'ascending' : 'descending')} className={`sticky top-0 border-r border-b border-line bg-surface p-0 font-medium ${className}`}>
        <button type="button" title={label} onClick={() => press(column)} className="flex h-8 w-full items-center gap-1 px-2 outline-offset-[-2px] hover:bg-sunken">
          <span className="max-w-40 truncate">{label === '' ? <span className="sr-only">Rows</span> : label}</span>
          {order && <Arrow size={12} aria-hidden className="shrink-0" />}
        </button>
      </th>
    )
  }
  return (
    <>
      <Notes notes={map.notes} />
      <Frame
        chart={chart}
        isTable
        table={() => ({ columns: [corner, ...x], rows: y.map((name, row) => [cell(name), ...cells[row]!.map((value) => cell(value ?? null, text(value)))]) })}
      >
        {() => (
          <div role="region" aria-label={`${chart.title}, cells`} tabIndex={0} className="h-full overflow-auto rounded-md border border-line">
            <table aria-label={chart.title} className="border-separate border-spacing-0 text-xs tabular-nums">
              <thead>
                <tr>
                  {heading(ROW_LABELS, corner, 'left-0 z-2 text-left')}
                  {x.map((name) => heading(name, name, 'z-1'))}
                </tr>
              </thead>
              <tbody>
                {y.map((name, row) => (
                  <tr key={name}>
                    <th scope="row" title={name} className="sticky left-0 z-1 max-w-56 truncate border-r border-b border-line bg-surface px-2 text-left font-medium">
                      {name}
                    </th>
                    {cells[row]!.map((value, column) => (
                      <td key={column} style={typeof value === 'number' ? heatColor(value, stops) : undefined} className="h-8 min-w-14 border-r border-b border-line px-2 text-center">
                        {text(value)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Frame>
    </>
  )
}
