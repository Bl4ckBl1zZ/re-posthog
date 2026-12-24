import { useMemo, useState } from 'react'

import type { FunnelStep, FunnelStepsResult, FunnelTrendResult, TrendResult } from '@/charts'

import { hiddenInFunnel, withHiddenValues } from './funnel-looks'
import { hiddenOf, withHidden } from './looks'
import { displayOf, type InsightQuery } from './query'

/** Forms of trends without a list of series, or with a list of other things. */
const WITHOUT = ['BoldNumber', 'Metric', 'BoxPlot', 'CalendarHeatmap', 'WorldMap', 'ActionsTable', 'TwoDimensionalHeatmap']

/** The first step of each value, or each line. */
const valuesOf = (results: unknown) =>
  (results as (FunnelStep | FunnelStep[] | FunnelTrendResult)[]).map((result) => (Array.isArray(result) ? result[0]! : result)).filter(Boolean)

/** Keys of the charts for what is hidden in the stored insight. Empty where nothing can be hidden. */
export function storedHidden(query: InsightQuery, results: unknown): string[] {
  if (!Array.isArray(results)) return []
  switch (query.kind) {
    case 'TrendsQuery':
      return WITHOUT.includes(displayOf(query)) ? [] : hiddenOf(query, results as TrendResult[])
    case 'StickinessQuery':
      return hiddenOf(query, results as TrendResult[])
    case 'FunnelsQuery':
      return query.funnelsFilter?.funnelVizType === 'time_to_convert' ? [] : hiddenInFunnel(query.funnelsFilter ?? {}, results as FunnelTrendResult[] | FunnelStepsResult)
    default:
      return []
  }
}

/** The insight with other series hidden. */
export function hideIn(query: InsightQuery, results: unknown, hidden: readonly string[]): InsightQuery {
  const keys = new Set(hidden)
  if (!Array.isArray(results)) return query
  switch (query.kind) {
    case 'TrendsQuery':
    case 'StickinessQuery':
      return withHidden(query, results as TrendResult[], keys)
    case 'FunnelsQuery':
      return { ...query, funnelsFilter: withHiddenValues(query.funnelsFilter ?? {}, valuesOf(results), keys) }
    default:
      return query
  }
}

export interface HiddenSeries {
  hidden: string[]
  onHiddenChange: (hidden: string[]) => void
}

/**
 * Which series are hidden, for the chart and for the boxes in the table below it. With `onChange` it is kept in the
 * insight. Without, it is for now, until other ones are stored as hidden.
 */
export function useHiddenSeries(query: InsightQuery | null, results: unknown, onChange?: (query: InsightQuery) => void): HiddenSeries {
  const stored = useMemo(() => (query ? storedHidden(query, results) : []), [query, results])
  const [toggled, setToggled] = useState<{ from: string; keys: string[] } | null>(null)
  const from = stored.join()
  if (onChange && query) return { hidden: stored, onHiddenChange: (keys) => onChange(hideIn(query, results, keys)) }
  return { hidden: toggled?.from === from ? toggled.keys : stored, onHiddenChange: (keys) => setToggled({ from, keys }) }
}
