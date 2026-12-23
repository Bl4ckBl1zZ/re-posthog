import { useMemo } from 'react'

import type { QueryNode } from '@/api/query'
import { BarChart, PieChart, SingleNumber, TimeSeriesChart } from '@/charts'
import { EmptyState } from '@/components/states'

import { byRow, type Choice, choose, isTime, overTime, type Rows, typesOf } from './chart-data'
import { type Display, fromInsight } from './node'

interface SqlChartProps {
  data: Rows
  choice: Choice
  display: Exclude<Display, 'ActionsTable'>
  title: string
  /** IANA name of the time zone of the project. */
  timezone: string
  computedAt?: string | undefined
  height?: number | undefined
  toolbar?: boolean | undefined
}

/** Whether the X column has times, so that values become lines. */
export const isOverTime = ({ columns, types }: Rows, { x }: Choice) => x !== null && isTime(types[columns.indexOf(x)])

/** The rows of a query as a chart. */
export function SqlChart({ data, choice, display, title, timezone, computedAt, height = 360, toolbar }: SqlChartProps) {
  const needsRows = display === 'ActionsPie' || !isOverTime(data, choice)
  const { results, interval, notes: made } = useMemo(
    () => (needsRows ? byRow(data, choice) : overTime(data, choice)),
    [needsRows, data, choice],
  )
  const [first] = choice.y
  if (data.rows.length === 0) return <EmptyState title="No rows">There is nothing to draw.</EmptyState>
  if (first === undefined) return <EmptyState title="No column with numbers">Add one to the query, such as count().</EmptyState>
  const common = { title, height, ...(toolbar !== undefined && { toolbar }) }
  if (display === 'BoldNumber') {
    const [one] = byRow({ ...data, rows: data.rows.slice(0, 1) }, { ...choice, y: [first] }).results
    return (
      <>
        <Notes notes={data.rows.length > 1 ? ['This is the first of several rows.'] : []} />
        <SingleNumber {...common} height={Math.min(height, 160)} value={one?.aggregated_value ?? null} />
      </>
    )
  }
  const isLine = display === 'ActionsLineGraph' || display === 'ActionsAreaGraph'
  const notes = needsRows && isLine ? [...made, 'A line needs a column with times. These are bars.'] : made
  return (
    <>
      <Notes notes={notes} />
      {display === 'ActionsPie' ? (
        <PieChart {...common} results={results} />
      ) : needsRows ? (
        <BarChart {...common} results={results} orientation="vertical" />
      ) : (
        <TimeSeriesChart
          {...common}
          results={results}
          interval={interval}
          timezone={timezone}
          {...(computedAt !== undefined && { computedAt })}
          display={display === 'ActionsLineGraph' ? 'line' : display === 'ActionsAreaGraph' ? 'area' : 'bar'}
          stacked={display === 'ActionsAreaGraph' || display === 'ActionsStackedBar'}
        />
      )}
    </>
  )
}

function Notes({ notes }: { notes: readonly string[] }) {
  return notes.map((note) => (
    <p key={note} className="mb-2 text-xs text-muted">
      {note}
    </p>
  ))
}

/** What the server answers to SQL, in an insight or from the query endpoint. */
export interface SqlAnswer {
  results: unknown
  columns?: readonly string[] | null | undefined
  types?: readonly (readonly [name: string, type: string])[] | null | undefined
}

/**
 * The parts of a chart for a stored insight. `null` for one that is a table, or that is not SQL. Used by
 * the pages of insights and dashboards: `const chart = storedChart(query, answer)` and `<SqlChart {...chart} />`.
 */
export function storedChart(query: QueryNode, { results, columns, types }: SqlAnswer): Pick<SqlChartProps, 'data' | 'choice' | 'display'> | null {
  const draft = fromInsight(query)
  if (!draft || draft.display === 'ActionsTable' || !Array.isArray(results) || !columns) return null
  const rows = results.filter((row): row is unknown[] => Array.isArray(row))
  const data = { columns, rows, types: types?.length === columns.length ? types.map(([, type]) => type) : typesOf(columns, rows) }
  return { data, choice: choose(data, draft.chart), display: draft.display }
}
