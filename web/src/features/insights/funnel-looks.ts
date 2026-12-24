/** What somebody chose for the values of a funnel's breakdown, stored as PostHog does. */
import { type BreakdownValue, type FunnelStep, type FunnelStepsResult, type ResultLook, seriesKey } from '@/charts'

import { colorLook } from '@/features/sql/looks'

import { type Customization, slotOf } from './looks'
import { type FunnelsFilter, without } from './query'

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
  // One alone has no box to tick.
  if (new Set(values.map(keyOfChart)).size < 2) return []
  const { hiddenLegendBreakdowns: stored } = filter
  const names = Array.isArray(stored) ? stored : []
  const isHidden = (value: Named) => chosen(filter, value).hidden === true || names.includes([value.breakdown_value].flat().join('::'))
  return [...new Set(values.filter(isHidden).map(keyOfChart))]
}

/** What was chosen for one value of the breakdown. */
export const chosenInFunnel = (filter: FunnelsFilter, result: { breakdown_value?: BreakdownValue }): Customization => chosen(filter, result)

/** Another colour for one value. `undefined` takes a choice back. */
export function customizeFunnel(filter: FunnelsFilter, result: { breakdown_value?: BreakdownValue }, changes: Customization): FunnelsFilter {
  const stored = (typeof filter.resultCustomizations === 'object' && filter.resultCustomizations !== null ? filter.resultCustomizations : {}) as Record<string, Customization>
  const key = keyOf(result)
  const { [key]: before, ...others } = stored
  const { assignmentBy: _by, ...next } = without({ ...before, ...changes })
  if (Object.keys(next).length > 0) others[key] = { assignmentBy: 'value', ...next }
  return without({ ...filter, resultCustomizations: Object.keys(others).length > 0 ? others : undefined })
}

/** Shows or hides values, in the list that PostHog has for funnels. */
export function withHiddenValues(filter: FunnelsFilter, results: readonly { breakdown_value?: BreakdownValue }[], hidden: ReadonlySet<string>): FunnelsFilter {
  const names = results.filter(({ breakdown_value }) => hidden.has(seriesKey({ order: 0, breakdown_value: breakdown_value ?? null }))).map(({ breakdown_value }) => [breakdown_value].flat().join('::'))
  // Those that were hidden in the other form are shown again first.
  const shown = results.reduce<FunnelsFilter>((next, result) => (chosen(next, result).hidden === true ? customizeFunnel(next, result, { hidden: undefined }) : next), filter)
  return without({ ...shown, hiddenLegendBreakdowns: names.length > 0 ? [...new Set(names)] : undefined })
}
