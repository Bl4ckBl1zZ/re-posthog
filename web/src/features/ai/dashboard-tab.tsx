import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ChartLine, Ellipsis, LayoutDashboard } from 'lucide-react'
import { useState } from 'react'

import type { QueryNode } from '@/api/query'
import { TimeSeriesChart, type TrendResult, type ValueFormat } from '@/charts'
import { Banner } from '@/components/banner'
import { IconButton } from '@/components/button'
import { Menu, MenuItems } from '@/components/menu'
import { Panel } from '@/components/page'
import { ErrorState, Skeleton } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { AddToDashboard } from '@/features/insights/add-to-dashboard'
import { newInsightLink } from '@/features/insights/links'
import { formatNumber, plural } from '@/lib/format'

import { type ModelUse, type Overview, overviewQuery } from './api'
import { formatCost, formatSeconds, formatTokens } from './format'
import { type Tile, tiles } from './insights'
import { NoEvents, PickButton } from './lists'
import type { AiState } from './state'

/** Every day between the first and the last, as a chart needs them. */
function daysBetween(days: Overview['days']): string[] {
  const [first, last] = [days[0]?.day, days.at(-1)?.day]
  if (first === undefined || last === undefined) return []
  const all: string[] = []
  for (let time = Date.parse(first); time <= Date.parse(last) && all.length < 2000; time += 86_400_000) {
    all.push(new Date(time).toISOString().slice(0, 10))
  }
  return all
}

const DOLLARS: ValueFormat = { kind: 'currency', currency: 'USD' }

/** What can be done with one box of numbers. */
function TileMenu({ teamId, tile, onAdd }: { teamId: number; tile: { name: string; query: QueryNode }; onAdd: (tile: { name: string; query: QueryNode }) => void }) {
  return (
    <Menu align="end" trigger={<IconButton size="sm" label={`More for ${tile.name}`} icon={<Ellipsis size={16} aria-hidden />} />}>
      <MenuItems
        items={[
          { label: 'Open as new insight', icon: <ChartLine size={14} aria-hidden />, href: newInsightLink(teamId, tile.query, { name: tile.name }) },
          { label: 'Add to dashboard', icon: <LayoutDashboard size={14} aria-hidden />, onSelect: () => onAdd(tile) },
        ]}
      />
    </Menu>
  )
}

export function DashboardTab({ ai }: { ai: AiState }) {
  const { teamId, timezone, change, filters } = ai
  const navigate = useNavigate()
  const overview = useQuery(overviewQuery(teamId, filters))
  const [added, setAdded] = useState<{ name: string; query: QueryNode } | null>(null)
  const { data, error } = overview
  if (error && !data) return <ErrorState error={error} onRetry={() => void overview.refetch()} />
  if (data?.days.length === 0) {
    return (
      <Panel>
        <NoEvents />
      </Panel>
    )
  }
  const days = data ? daysBetween(data.days) : []
  const byDay = new Map(data?.days.map((day) => [day.day, day]))
  type Day = Overview['days'][number]
  const line = (label: string, order: number, read: (day: Day) => number | null, missing: number | null = 0): TrendResult => {
    const values = days.map((day) => {
      const found = byDay.get(day)
      return found ? read(found) : missing
    })
    return { label, order, days, data: values, count: values.reduce<number>((sum, value) => sum + (value ?? 0), 0) }
  }
  const byId = new Map(tiles(ai).map((tile) => [tile.id, tile]))
  const charts: { id: Tile['id']; results: TrendResult[]; format?: ValueFormat; stacked?: boolean }[] = [
    { id: 'cost', results: [line('Cost', 0, (day) => day.cost)], format: DOLLARS },
    {
      id: 'tokens',
      results: [line('Input', 0, (day) => day.input_tokens), line('Output', 1, (day) => day.output_tokens)],
      format: { kind: 'short' },
      stacked: true,
    },
    { id: 'latency', results: [line('Latency', 0, (day) => day.latency_p95, null)], format: { kind: 'duration' } },
    { id: 'calls', results: [line('Calls', 0, (day) => day.generations), line('Errors', 1, (day) => day.errors)] },
  ]
  /** The traces of one day, which is what somebody who sees a peak wants next. */
  const openDay = (day: string, id: Tile['id']) =>
    void navigate({
      to: '/project/$teamId/ai',
      params: { teamId },
      search: { ...ai.search, view: 'traces', from: day.slice(0, 10), to: day.slice(0, 10), ...(id === 'cost' && { sort: 'cost' }), ...(id === 'latency' && { sort: 'latency' }) },
    })
  const models = byId.get('models')
  return (
    <div className="flex flex-col gap-4">
      <Totals data={data} />
      {data && data.totals.without_cost > 0 && (
        <Banner>
          {plural(data.totals.without_cost, 'call')} went to models without a known price, so their cost is missing. Send{' '}
          <code className="font-mono text-xs">$ai_input_token_price</code> and <code className="font-mono text-xs">$ai_output_token_price</code> with them.
        </Banner>
      )}
      <div className="grid gap-4 lg:grid-cols-2">
        {charts.map(({ id, results, format, stacked }) => {
          const tile = byId.get(id)
          if (!tile) return null
          return (
            <Panel key={id} title={tile.name} actions={<TileMenu teamId={teamId} tile={tile} onAdd={setAdded} />}>
              {data ? (
                <TimeSeriesChart
                  title={tile.name}
                  results={results}
                  interval="day"
                  timezone={timezone}
                  height={200}
                  display={id === 'tokens' ? 'bar' : 'line'}
                  onPointClick={({ day }) => day !== null && openDay(day, id)}
                  {...(format && { format })}
                  {...(stacked && { stacked })}
                />
              ) : (
                <Skeleton className="h-50" />
              )}
            </Panel>
          )
        })}
      </div>
      <Panel title="Models" flush actions={models && <TileMenu teamId={teamId} tile={models} onAdd={setAdded} />}>
        <DataTable
          label="Models"
          columns={modelColumns((model) => change({ model }))}
          rows={data?.models}
          rowKey={(row) => `${row.model} ${row.provider}`}
          defaultSort={{ column: 'cost', descending: true }}
        />
      </Panel>
      <AddToDashboard {...(added && { query: added.query, name: added.name })} open={added !== null} onClose={() => setAdded(null)} />
    </div>
  )
}

function Totals({ data }: { data: Overview | undefined }) {
  const totals = data?.totals
  const items: [label: string, value: string | undefined, more?: string | undefined][] = [
    ['Cost', totals && formatCost(totals.cost)],
    ['Calls', totals && formatNumber(totals.generations), totals && plural(totals.traces, 'trace')],
    ['Tokens', totals && formatTokens(totals.input_tokens + totals.output_tokens), totals && `${formatTokens(totals.output_tokens)} output`],
    ['Average latency', totals && formatSeconds(totals.latency_avg), totals && `95%: ${formatSeconds(totals.latency_p95)}`],
    ['Errors', totals && formatNumber(totals.errors)],
    ['Users', totals && formatNumber(totals.users)],
  ]
  return (
    <dl className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-6">
      {items.map(([label, value, more]) => (
        <div key={label} className="rounded-lg border border-line bg-surface px-4 py-3">
          <dt className="text-muted">{label}</dt>
          <dd>
            <span className="block text-xl font-semibold tabular-nums">{value ?? <Skeleton className="my-1 h-5 w-16" />}</span>
            <span className="block min-h-4 text-xs text-muted">{more}</span>
          </dd>
        </div>
      ))}
    </dl>
  )
}

const right = 'right' as const

function modelColumns(onModel: (model: string) => void): Column<ModelUse>[] {
  return [
    {
      id: 'model',
      header: 'Model',
      cell: (row) => (row.model === '' ? <span className="text-muted">Not known</span> : <PickButton onClick={() => onModel(row.model)}>{row.model}</PickButton>),
      sortValue: (row) => row.model,
    },
    { id: 'provider', header: 'Provider', belowOnPhone: true, cell: (row) => row.provider, sortValue: (row) => row.provider },
    { id: 'cost', header: 'Cost', align: right, cell: (row) => formatCost(row.cost), sortValue: (row) => row.cost },
    { id: 'calls', header: 'Calls', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.generations), sortValue: (row) => row.generations },
    { id: 'input', header: 'Input tokens', align: right, belowOnPhone: true, cell: (row) => formatTokens(row.input_tokens), sortValue: (row) => row.input_tokens },
    { id: 'output', header: 'Output tokens', align: right, belowOnPhone: true, cell: (row) => formatTokens(row.output_tokens), sortValue: (row) => row.output_tokens },
    { id: 'latency', header: 'Latency (95%)', align: right, belowOnPhone: true, cell: (row) => formatSeconds(row.latency_p95), sortValue: (row) => row.latency_p95 },
    { id: 'errors', header: 'Errors', align: right, belowOnPhone: true, cell: (row) => formatNumber(row.errors), sortValue: (row) => row.errors },
  ]
}
