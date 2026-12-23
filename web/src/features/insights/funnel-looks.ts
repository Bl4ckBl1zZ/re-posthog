/** What somebody chose for the values of a funnel's breakdown, stored as PostHog does. */
import { type BreakdownValue, type FunnelStep, type FunnelStepsResult, type ResultLook, seriesKey } from '@/charts'

import { colorLook } from '@/features/sql/looks'

import { type Customization, slotOf } from './looks'
import type { FunnelsFilter } from './query'

interface Named {
  breakdown_value?: BreakdownValue
  /** Of a line, its place. Of a step, the number of the step. */
  order?: number
  days?: string[]
}

/** PostHog writes a list with one value as the value. */
const single = (value: BreakdownValue | undefined) => (Array.isArray(value) && value.length === 1 ? value[0] : value)
const keyOf = ({ breakdown_value }: Named) => JSON.stringify({ breakdown_value: single(breakdown_value) })

function chosen({ resultCustomizations }: FunnelsFilter, result: Named): Customization {
  const stored = (typeof resultCustomizations === 'object' && resultCustomizations !== null ? resultCustomizations : {}) as Record<string, Customization>
  const key = keyOf(result)
  return Object.hasOwn(stored, key) ? (stored[key] ?? {}) : {}
}

/** The results with the colours that were chosen for them. */
export function withFunnelColors<Result extends Named & { look?: ResultLook }>(filter: FunnelsFilter, results: readonly Result[], hasOwnTheme = false): Result[] {
  return results.map((result) => {
    const { color, customColor } = chosen(filter, result)
    const slot = slotOf(color, hasOwnTheme)
    const look: ResultLook = { ...result.look, ...(slot !== undefined && { slot }), ...colorLook(customColor) }
    return Object.keys(look).length > 0 ? { ...result, look } : result
  })
}

export function withStepColors(filter: FunnelsFilter, results: FunnelStepsResult, hasOwnTheme = false): FunnelStepsResult {
  const isNested = (list: FunnelStepsResult): list is FunnelStep[][] => Array.isArray(list[0])
  return isNested(results) ? results.map((steps) => withFunnelColors(filter, steps, hasOwnTheme)) : withFunnelColors(filter, results, hasOwnTheme)
}

/** Keys of the charts for the values that are hidden at first. */
export function hiddenInFunnel(filter: FunnelsFilter, results: readonly (Named | readonly Named[])[]): string[] {
  const values = results.map((result) => (Array.isArray(result) ? (result as readonly Named[])[0]! : (result as Named))).filter(Boolean)
  const keyOfChart = ({ breakdown_value, order = 0, days }: Named) => seriesKey({ order: days ? order : 0, breakdown_value: breakdown_value ?? null })
  // Without another one there is no legend to show it again.
  if (new Set(values.map(keyOfChart)).size < 2) return []
  const { hiddenLegendBreakdowns: stored } = filter
  const names = Array.isArray(stored) ? stored : []
  const isHidden = (value: Named) => chosen(filter, value).hidden === true || names.includes([value.breakdown_value].flat().join('::'))
  return [...new Set(values.filter(isHidden).map(keyOfChart))]
}
