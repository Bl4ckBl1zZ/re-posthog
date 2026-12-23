/** Colours that a dashboard has fixed for values of a breakdown, in PostHog's format. */
import { createContext } from 'react'

import { type FunnelStep, type FunnelStepsResult, type RetentionResult, seriesKey, type TrendResult } from '@/charts'
import type { BreakdownFilter } from '@/components/series/breakdown'

import { slotOf } from './looks'
import type { InsightQuery } from './query'

export interface BreakdownColor {
  breakdownValue: string
  /** `event` if it is left out. */
  breakdownType?: string | null
  /** See `propertyKey`. Older ones have none and count for every property. */
  breakdownProperty?: string | null
  /** `preset-1` and so on: a place in the theme. */
  colorToken: string | null
  source?: 'auto' | 'manual'
}

/** Of the dashboard around an insight. `null`: it is on none. */
export const DashboardColors = createContext<readonly BreakdownColor[] | null>(null)

/** PostHog joins the parts of several breakdowns with this. */
const JOIN = '\u001f'

export const valueKey = (value: unknown): string | null =>
  Array.isArray(value) ? value.join(JOIN) : typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean' ? String(value) : null

/** What a query breaks down by, so that "Chrome" of one property is not that of another. */
export function propertyKey(filter: BreakdownFilter | null | undefined): string | null {
  const part = (type: string, group: number | null | undefined, property: string) => `${type}:${type === 'group' ? (group ?? '') : ''}:${property}`
  if (filter?.breakdowns?.length) return filter.breakdowns.map(({ type, group_type_index, property }) => part(type, group_type_index, property)).join(JOIN)
  if (filter?.breakdown === undefined || filter.breakdown === null) return null
  const type = filter.breakdown_type ?? 'event'
  if (type === 'cohort') return 'cohort'
  return part(type, filter.breakdown_group_type_index, String(valueKey(filter.breakdown)))
}

/** The colour of a value: that of its property first, and else that of any. */
export function findColor(colors: readonly BreakdownColor[], value: unknown, filter: BreakdownFilter | null | undefined): BreakdownColor | undefined {
  const key = valueKey(value)
  if (key === null) return undefined
  const property = propertyKey(filter)
  const type = filter?.breakdown_type ?? 'event'
  const same = colors.filter(({ breakdownValue }) => valueKey(breakdownValue) === key)
  return (
    same.find(({ breakdownProperty }) => (breakdownProperty ?? null) !== null && breakdownProperty === property) ??
    same.find(({ breakdownProperty, breakdownType }) => (breakdownProperty ?? null) === null && (breakdownType ?? 'event') === type)
  )
}

type Named = Pick<TrendResult, 'breakdown_value' | 'look'> & { order?: number; label?: string }

/**
 * A slot for each result, or `undefined` if none has a fixed colour. The others keep their place
 * unless a fixed one has it: two values of one chart must not look the same.
 */
export function fixedSlots(
  results: readonly Named[],
  filter: BreakdownFilter | null | undefined,
  colors: readonly BreakdownColor[],
  hasOwnTheme: boolean,
  /** What the insight has chosen itself. A dashboard counts more. */
  chosen: readonly (number | undefined)[] = [],
): number[] | undefined {
  const fixed = results.map(({ breakdown_value }) => slotOf(findColor(colors, breakdown_value, filter)?.colorToken ?? undefined, hasOwnTheme))
  if (fixed.every((slot) => slot === undefined)) return undefined
  const known = new Map<string, number>()
  const taken = new Set<number>()
  results.forEach((result, index) => {
    const slot = fixed[index] ?? chosen[index]
    if (slot === undefined) return
    known.set(seriesKey(result), slot)
    taken.add(slot)
  })
  let place = 0
  return results.map((result) => {
    const key = seriesKey(result)
    if (!known.has(key)) {
      while (taken.has(place)) place++
      known.set(key, place++)
    }
    return known.get(key)!
  })
}

/** A colour of one's own from the insight is drawn before its place in the theme, so it goes where the dashboard has one. */
export function withoutOwnColors<Item extends Named>(items: readonly Item[], filter: BreakdownFilter | null | undefined, colors: readonly BreakdownColor[] | null): Item[] {
  return items.map((item) => {
    if (item.look?.color === undefined || !colors || !findColor(colors, item.breakdown_value, filter)?.colorToken) return item
    const { color: _own, ...look } = item.look
    return { ...item, look }
  })
}

/** The results of funnels and retention with the fixed colours. Those that they have already are the insight's own. Those of trends get them with their other looks. */
export function withFixedColors(query: InsightQuery, results: unknown, colors: readonly BreakdownColor[] | null, hasOwnTheme: boolean): unknown {
  if (!colors?.length || !Array.isArray(results) || results.length === 0) return results
  const filter = query.breakdownFilter
  const paint = <Item extends Named>(own: readonly Item[]): Item[] => {
    const items = withoutOwnColors(own, filter, colors)
    const slots = fixedSlots(items, filter, colors, hasOwnTheme, items.map(({ look }) => look?.slot))
    return slots ? items.map((item, index) => ({ ...item, look: { ...item.look, slot: slots[index]! } })) : items
  }
  if (query.kind === 'RetentionQuery') return paint((results as RetentionResult[]).map((row) => ({ ...row, order: 0 })))
  if (query.kind !== 'FunnelsQuery') return results
  if (!Array.isArray(results[0])) return paint(results as Named[])
  const lists = results as Exclude<FunnelStepsResult, FunnelStep[]>
  const values: Named[] = lists.map(([step]) => ({ breakdown_value: step?.breakdown_value ?? null, order: 0, ...(step?.look && { look: step.look }) }))
  const painted = paint(values)
  return lists.map((steps, index) => {
    const look = painted[index]?.look
    return look ? steps.map((step) => ({ ...step, look })) : steps
  })
}
