import { useMemo, useState } from 'react'

import {
  type BoxPlotResult,
  formatDuration,
  formatShare,
  formatValue,
  type FunnelGroup,
  type FunnelStepsResult,
  type FunnelTimeToConvertResult,
  type FunnelTrendResult,
  readFunnel,
  seriesKey,
  slotColor,
} from '@/charts'
import { Badge } from '@/components/badge'
import { PickBox } from '@/components/switch'
import { colorLook } from '@/features/sql/looks'

import { type Actors, funnelActors } from './actors'
import { breakdownIcons } from './breakdown-icons'
import { ColorMenu } from './color-menu'
import { type DetailColumn, DetailsCard, detailsData, DetailsTable, NumberButton } from './details-table'
import { chosenInFunnel, customizeFunnel, withStepColors } from './funnel-looks'
import type { HiddenSeries } from './hidden'
import { slotOf } from './looks'
import { type InsightQuery, optionalSteps, without } from './query'
import { headOf } from './results-table'
import { useOwnColors } from './themes'

interface FunnelTableProps {
  query: InsightQuery
  /** Only while somebody edits. */
  onChange?: ((query: InsightQuery) => void) | undefined
  results: unknown
  title: string
  series: HiddenSeries
  onPick?: ((actors: Actors) => void) | undefined
}

const share = (value: number | undefined) => formatShare(value ?? 0)
const time = (value: number | null | undefined) => (value === null || value === undefined ? '–' : formatDuration(value))

/** Every number of a funnel of steps: a row for each value of the breakdown, and columns for each step. */
export function FunnelTable({ query, onChange, results, title, series, onPick }: FunnelTableProps) {
  const hasOwnTheme = useOwnColors() !== undefined
  const filter = query.funnelsFilter ?? {}
  const funnel = useMemo(() => readFunnel(withStepColors(query.funnelsFilter ?? {}, results as FunnelStepsResult, hasOwnTheme), optionalSteps(query)), [query, results, hasOwnTheme])
  const [local, setLocal] = useState<{ order: string | undefined } | null>(null)
  const { groups, names } = funnel
  const keys = [...new Set(groups.map(({ key }) => key))]
  const hidden = new Set(series.hidden)
  const isCompared = groups.some(({ previous }) => previous)
  // The chart has the same order, so it is kept in the insight.
  const order = local && !onChange ? local.order : (filter.breakdownSorting ?? undefined)
  const setOrder = (next: string | undefined) => (onChange ? onChange({ ...query, funnelsFilter: without({ ...filter, breakdownSorting: next }) }) : setLocal({ order: next }))
  const pick = (group: FunnelGroup, step: number, converted: boolean) =>
    onPick?.(
      funnelActors.step(query, {
        step,
        converted,
        breakdown_value: group.breakdown_value,
        compare_label: group.previous ? 'previous' : 'current',
        count: converted ? (group.steps[step]?.count ?? 0) : (group.steps[step]?.dropped ?? 0),
      }),
    )
  const count = (group: FunnelGroup, step: number, converted: boolean, words: string) => {
    const bar = group.steps[step]
    if (!bar) return '–'
    const text = formatValue(converted ? bar.count : bar.dropped)
    return (
      <NumberButton label={`${group.label}, ${names[step]}, ${words}: ${text}. Show the people`} onClick={onPick ? () => pick(group, step, converted) : undefined}>
        {text}
      </NumberButton>
    )
  }
  const icons = breakdownIcons(query.breakdownFilter)
  const columns: DetailColumn<FunnelGroup>[] = [
    {
      id: 'breakdown_value',
      name: 'Breakdown',
      head: (
        <span className="flex items-center gap-2">
          {keys.length > 1 && (
            <PickBox label="Show all values" checked={hidden.size === 0} some={hidden.size < keys.length} onChange={() => series.onHiddenChange(hidden.size === 0 ? keys : [])} />
          )}
          Breakdown
        </span>
      ),
      value: ({ label }) => label,
      cell: (group) => {
        const { key, label, previous, breakdown_value } = group
        const { color, customColor } = chosenInFunnel(filter, breakdown_value === undefined ? {} : { breakdown_value })
        return (
          <span className="flex items-center gap-2">
            {keys.length > 1 && (
              <PickBox
                label={`Show ${label}`}
                checked={!hidden.has(key)}
                onChange={(isShown) => series.onHiddenChange(isShown ? series.hidden.filter((other) => other !== key) : [...series.hidden, key])}
              />
            )}
            {onChange && keys.length > 1 && (
              <ColorMenu
                name={label}
                slot={slotOf(color, hasOwnTheme) ?? keys.indexOf(key)}
                color={colorLook(customColor).color}
                usual={keys.indexOf(key)}
                onPick={(next) => onChange({ ...query, funnelsFilter: customizeFunnel(filter, breakdown_value === undefined ? {} : { breakdown_value }, { color: next, customColor: undefined }) })}
              />
            )}
            <span className="min-w-28 wrap-anywhere">
              {icons?.(breakdown_value)}
              {keys.length > 1 ? label : 'Baseline'}
            </span>
            {isCompared && <Badge>{previous ? 'Previous' : 'Current'}</Badge>}
          </span>
        )
      },
    },
    {
      id: 'total_conversion',
      name: 'Total conversion',
      align: 'right',
      value: ({ steps }) => steps.at(-1)?.fromFirst ?? 0,
      text: ({ steps }) => share(steps.at(-1)?.fromFirst),
      cell: ({ steps }) => share(steps.at(-1)?.fromFirst),
    },
    ...names.flatMap((name, step): DetailColumn<FunnelGroup>[] => {
      const group = `${step + 1}. ${name}`
      const words = step === 0 ? 'Entered' : 'Converted'
      const column = (id: string, title: string, value: (row: FunnelGroup) => number | null, cell: DetailColumn<FunnelGroup>['cell'], text?: (row: FunnelGroup) => string): DetailColumn<FunnelGroup> => ({
        id: `step_${step}_${id}`,
        name: title,
        group,
        align: 'right',
        value,
        cell,
        text,
      })
      const soFar = ({ steps }: FunnelGroup) => share(steps[step]?.fromFirst)
      const all = [
        column('conversion', words, ({ steps }) => steps[step]?.count ?? null, (row) => count(row, step, true, words)),
        ...(step > 0 ? [column('dropoff', 'Dropped off', ({ steps }) => steps[step]?.dropped ?? null, (row) => count(row, step, false, 'Dropped off'))] : []),
        column('conversion_so_far', 'Conversion so far', ({ steps }) => steps[step]?.fromFirst ?? null, soFar, soFar),
      ]
      if (step === 0) return all
      const fromPrevious = ({ steps }: FunnelGroup) => share(steps[step]?.fromPrevious)
      const median = ({ steps }: FunnelGroup) => time(steps[step]?.median)
      const average = ({ steps }: FunnelGroup) => time(steps[step]?.average)
      return [
        ...all,
        column('conversion_from_prev', 'Conversion from previous', ({ steps }) => steps[step]?.fromPrevious ?? null, fromPrevious, fromPrevious),
        column('median_time', 'Median time', ({ steps }) => steps[step]?.median ?? null, median, median),
        column('average_time', 'Average time', ({ steps }) => steps[step]?.average ?? null, average, average),
      ]
    }),
  ]
  return (
    <DetailsCard title={title} data={() => detailsData(groups, columns, order)}>
      <DetailsTable
        label={`Detailed results of ${title}`}
        columns={columns}
        rows={groups}
        rowKey={({ key, previous }) => `${key} ${previous}`}
        ribbon={({ color, slot }) => color ?? slotColor(slot)}
        isFaded={({ key }) => hidden.has(key)}
        order={order}
        onOrder={setOrder}
      />
    </DetailsCard>
  )
}

/** Conversion by the date on which people entered. */
export function FunnelTrendTable({ query, results, title, series, onPick }: FunnelTableProps) {
  const [order, setOrder] = useState<string | undefined>()
  const list = results as FunnelTrendResult[]
  const hidden = new Set(series.hidden)
  const nameOf = (result: FunnelTrendResult) =>
    `${result.breakdown_value === undefined || result.breakdown_value === null ? 'Conversion' : [result.breakdown_value].flat().join(' · ')}${result.compare_label === 'previous' ? ' (previous)' : ''}`
  const days = list[0]?.days ?? []
  const icons = breakdownIcons(query.breakdownFilter)
  const columns: DetailColumn<FunnelTrendResult>[] = [
    {
      id: 'name',
      name: 'Breakdown',
      value: nameOf,
      cell: (result) => (
        <>
          {icons?.(result.breakdown_value)}
          {nameOf(result)}
        </>
      ),
    },
    ...days.map((day, index): DetailColumn<FunnelTrendResult> => {
      const write = (result: FunnelTrendResult) => formatValue(result.data[index] ?? null, { kind: 'percentage' })
      return {
        id: `data-${index}`,
        name: headOf(day, query.interval),
        align: 'right',
        value: (result) => result.data[index] ?? null,
        cell: (result) => (
          <NumberButton
            label={`${nameOf(result)}, ${day}: ${write(result)}. Show the people`}
            onClick={
              onPick &&
              (() => {
                const actors = funnelActors.trend(query, { result, resultIndex: list.indexOf(result), index, day: result.days[index] ?? null, value: result.data[index] ?? null })
                if (actors) onPick(actors)
              })
            }
          >
            {write(result)}
          </NumberButton>
        ),
      }
    }),
  ]
  return (
    <DetailsCard title={title} data={() => detailsData(list, columns, order)}>
      <DetailsTable
        label={`Detailed results of ${title}`}
        columns={columns}
        rows={list}
        rowKey={(result) => `${seriesKey({ order: result.order ?? 0, breakdown_value: result.breakdown_value ?? null })} ${result.compare_label ?? ''}`}
        isFaded={(result) => hidden.has(seriesKey({ order: result.order ?? 0, breakdown_value: result.breakdown_value ?? null }))}
        order={order}
        onOrder={setOrder}
      />
    </DetailsCard>
  )
}

interface Bin {
  from: number
  to: number | undefined
  count: number
  share: number
  label: string
}

/** How many people took how long. */
export function TimeTable({ results, title }: Pick<FunnelTableProps, 'results' | 'title'>) {
  const [order, setOrder] = useState<string | undefined>()
  const lists = (Array.isArray(results) ? results : [results]) as FunnelTimeToConvertResult[]
  const rows = lists.flatMap(({ bins, compare_label }) => {
    const all = bins.reduce((sum, [, count]) => sum + count, 0)
    return bins.map(([from, count], index): Bin => ({ from, to: bins[index + 1]?.[0], count, share: all > 0 ? count / all : 0, label: lists.length > 1 ? (compare_label === 'previous' ? 'Previous' : 'Current') : '' }))
  })
  const range = ({ from, to }: Bin) => (to === undefined ? `${formatDuration(from)} or more` : `${formatDuration(from)} – ${formatDuration(to)}`)
  const columns: DetailColumn<Bin>[] = [
    { id: 'time', name: 'Time to convert', value: ({ from }) => from, text: range, cell: (bin) => <span className="flex items-center gap-2">{range(bin)}{bin.label && <Badge>{bin.label}</Badge>}</span> },
    { id: 'count', name: 'People', align: 'right', value: ({ count }) => count, cell: ({ count }) => formatValue(count) },
    { id: 'share', name: 'Share', align: 'right', value: (bin) => bin.share, text: (bin) => share(bin.share), cell: (bin) => share(bin.share) },
  ]
  return (
    <DetailsCard title={title} data={() => detailsData(rows, columns, order)}>
      <DetailsTable label={`Detailed results of ${title}`} columns={columns} rows={rows} rowKey={({ from, label }) => `${label} ${from}`} order={order} onOrder={setOrder} />
    </DetailsCard>
  )
}

/** The numbers of each box of a box plot. */
export function BoxTable({ query, results, title }: Pick<FunnelTableProps, 'query' | 'results' | 'title'>) {
  const [order, setOrder] = useState<string | undefined>()
  const rows = (results as BoxPlotResult[]).filter(({ count }) => count > 0)
  const several = new Set(rows.map(({ series_index }) => series_index)).size > 1
  const number = (id: 'count' | 'min' | 'p25' | 'median' | 'mean' | 'p75' | 'max', name: string): DetailColumn<BoxPlotResult> => ({
    id,
    name,
    align: 'right',
    value: (row) => row[id],
    cell: (row) => formatValue(row[id]),
  })
  const columns: DetailColumn<BoxPlotResult>[] = [
    { id: 'day', name: 'Date', value: ({ day }) => day, cell: ({ day }) => headOf(day, query.interval) },
    ...(several ? [{ id: 'series', name: 'Series', value: ({ series_label }: BoxPlotResult) => series_label, cell: ({ series_label }: BoxPlotResult) => series_label }] : []),
    number('count', 'Count'),
    number('min', 'Min'),
    number('p25', '25th percentile'),
    number('median', 'Median'),
    number('mean', 'Mean'),
    number('p75', '75th percentile'),
    number('max', 'Max'),
  ]
  return (
    <DetailsCard title={title} data={() => detailsData(rows, columns, order)}>
      <DetailsTable label={`Detailed results of ${title}`} columns={columns} rows={rows} rowKey={({ day, series_index }) => `${day} ${series_index}`} order={order} onOrder={setOrder} />
    </DetailsCard>
  )
}
