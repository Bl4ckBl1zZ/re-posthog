import type { ReactNode } from 'react'

import type { QueryNode } from '@/api/query'
import {
  BarChart,
  breakdownLabel,
  formatValue,
  FunnelChart,
  FunnelTrendChart,
  type FunnelStepsResult,
  type FunnelTimeToConvertResult,
  type FunnelTrendResult,
  type Interval,
  LifecycleChart,
  type LifecycleResult,
  PathsChart,
  type PathsLink,
  PieChart,
  type RetentionResult,
  RetentionTable,
  SingleNumber,
  StickinessChart,
  type StickinessResult,
  TimeSeriesChart,
  TimeToConvertChart,
  type TrendResult,
  type ValueFormat,
  type ValueFormatKind,
  WorldMap,
} from '@/charts'
import { EmptyState } from '@/components/states'

import type { InsightAnswer } from './api'
import { type Fields, fields, innerQuery, text } from './names'

const FORMATS: readonly string[] = [
  'numeric', 'short', 'duration', 'duration_ms', 'percentage', 'percentage_scaled', 'currency',
] satisfies ValueFormatKind[]

function formatOf(filter: Fields): ValueFormat {
  const kind = text(filter.aggregationAxisFormat) ?? 'numeric'
  const [prefix, postfix, decimals] = [text(filter.aggregationAxisPrefix), text(filter.aggregationAxisPostfix), filter.decimalPlaces]
  return {
    kind: FORMATS.includes(kind) ? (kind as ValueFormatKind) : 'numeric',
    ...(prefix !== undefined && { prefix }),
    ...(postfix !== undefined && { postfix }),
    ...(typeof decimals === 'number' && { decimals }),
  }
}

const isEmpty = (result: unknown) => result === null || result === undefined || (Array.isArray(result) && result.length === 0)

export interface InsightResultProps {
  query: QueryNode
  answer: InsightAnswer
  title: string
  /** Of the place it has, in pixels. */
  height: number
  timezone: string
  weekStart?: 0 | 1 | undefined
}

/** Draws the stored result of any insight. It asks the server for nothing, so shared pages can use it. */
export function InsightResult({ query: stored, answer, title, height, timezone, weekStart }: InsightResultProps) {
  const query = innerQuery(stored)
  const { result } = answer
  if (isEmpty(result)) return <EmptyState title="No data">Nothing fits these filters and dates.</EmptyState>
  const base = { title, height: Math.max(120, height), toolbar: false }
  const time = {
    timezone,
    ...(weekStart !== undefined && { weekStart }),
    ...(answer.last_refresh && { computedAt: answer.last_refresh }),
  }
  const interval = (text(query.interval) ?? 'day') as Interval
  const withLegend = { ...base, height: Math.max(120, height - 40) }
  switch (query.kind) {
    case 'TrendsQuery':
      return <Trends query={query} results={result as TrendResult[]} base={base} withLegend={withLegend} time={{ ...time, interval }} />
    case 'FunnelsQuery': {
      const filter = fields(query.funnelsFilter)
      const view = text(filter.funnelVizType) ?? 'steps'
      if (view === 'time_to_convert') return <TimeToConvertChart {...base} results={result as FunnelTimeToConvertResult} />
      if (view === 'trends') {
        return <FunnelTrendChart {...withLegend} {...time} interval={interval} results={result as FunnelTrendResult[]} />
      }
      return (
        <FunnelChart
          {...withLegend}
          results={result as FunnelStepsResult}
          direction={filter.layout === 'horizontal' ? 'down' : 'right'}
          reference={filter.funnelStepReference === 'previous' ? 'previous' : 'first'}
        />
      )
    }
    case 'RetentionQuery': {
      const filter = fields(query.retentionFilter)
      const period = (text(filter.period) ?? 'Day').toLowerCase() as Interval
      return <RetentionTable {...base} {...time} interval={period} results={result as RetentionResult[]} />
    }
    case 'PathsQuery':
      return <PathsChart {...base} results={result as PathsLink[]} />
    case 'StickinessQuery':
      return <StickinessChart {...withLegend} interval={interval} results={result as StickinessResult[]} />
    case 'LifecycleQuery':
      return <LifecycleChart {...withLegend} {...time} interval={interval} results={result as LifecycleResult[]} />
    default:
      return <Rows stored={stored} answer={answer} base={base} />
  }
}

interface TrendsProps {
  query: QueryNode
  results: TrendResult[]
  base: { title: string; height: number; toolbar: boolean }
  withLegend: { title: string; height: number; toolbar: boolean }
  time: { timezone: string; weekStart?: 0 | 1; computedAt?: string; interval: Interval }
}

function Trends({ query, results, base, withLegend, time }: TrendsProps) {
  const filter = fields(query.trendsFilter)
  const format = formatOf(filter)
  const display = text(filter.display) ?? 'ActionsLineGraph'
  const total = (item: TrendResult | undefined) => item?.aggregated_value ?? item?.count ?? null
  switch (display) {
    case 'BoldNumber':
    case 'Metric': {
      const previous = results.find(({ compare_label }) => compare_label === 'previous')
      const current = results.find(({ compare_label }) => compare_label !== 'previous')
      return (
        <SingleNumber
          {...base}
          format={format}
          value={total(current)}
          {...(previous && { previous: total(previous) })}
          {...(current && display === 'Metric' && { trend: current.data })}
        />
      )
    }
    case 'ActionsBarValue':
      return <BarChart {...base} results={results} format={format} />
    case 'ActionsPie':
      return <PieChart {...withLegend} results={results} format={format} />
    case 'WorldMap':
      return <WorldMap {...base} results={results} format={format} />
    case 'ActionsTable':
      return (
        <Table
          title={base.title}
          columns={['Series', 'Total']}
          rows={results.map((item) => [
            [item.custom_name ?? item.label, item.compare_label === 'previous' ? '(before)' : ''].join(' ').trim() ||
              breakdownLabel(item.breakdown_value ?? null),
            formatValue(total(item), format),
          ])}
        />
      )
    default: {
      const bars = display === 'ActionsBar' || display === 'ActionsStackedBar' || display === 'ActionsUnstackedBar'
      const area = display === 'ActionsAreaGraph'
      return (
        <TimeSeriesChart
          {...withLegend}
          {...time}
          results={results}
          format={format}
          display={bars ? 'bar' : area ? 'area' : 'line'}
          stacked={area || (bars && display !== 'ActionsUnstackedBar')}
          percent={filter.showPercentStackView === true}
          log={filter.yAxisScaleType === 'log10'}
        />
      )
    }
  }
}

/** SQL and event lists. */
function Rows({ stored, answer, base }: { stored: QueryNode; answer: InsightAnswer; base: TrendsProps['base'] }) {
  const rows = answer.result
  if (!Array.isArray(rows)) return <EmptyState title="This kind of insight cannot be shown here" />
  const first: unknown = Array.isArray(rows[0]) ? (rows[0] as unknown[])[0] : undefined
  if (stored.display === 'BoldNumber' && rows.length === 1 && (typeof first === 'number' || first === null)) {
    return <SingleNumber {...base} value={first} />
  }
  const list = rows as unknown[]
  const columns = answer.columns ?? list.slice(0, 1).flatMap((row) => (Array.isArray(row) ? row.map((_, i) => `Column ${i + 1}`) : ['Value']))
  return (
    <Table
      title={base.title}
      columns={columns}
      rows={list.slice(0, 500).map((row) => (Array.isArray(row) ? row : [row]).map(showCell))}
      note={answer.hasMore || list.length > 500 ? 'There are more rows. Open the insight to see them.' : undefined}
    />
  )
}

function showCell(value: unknown): string {
  if (value === null || value === undefined) return ''
  return typeof value === 'string' ? value : JSON.stringify(value)
}

interface TableProps {
  title: string
  columns: string[]
  rows: string[][]
  note?: ReactNode
}

function Table({ title, columns, rows, note }: TableProps) {
  return (
    <>
      <table aria-label={title} className="w-full text-left">
        <thead>
          <tr className="border-b border-line text-xs text-muted">
            {columns.map((name, index) => (
              <th key={index} scope="col" className="px-3 py-1.5 font-medium whitespace-nowrap">
                {name}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, index) => (
            <tr key={index} className="border-b border-line last:border-0">
              {row.map((cell, column) => (
                <td key={column} className="max-w-96 truncate px-3 py-1.5 tabular-nums" title={cell}>
                  {cell}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {note && <p className="px-3 py-2 text-xs text-muted">{note}</p>}
    </>
  )
}
