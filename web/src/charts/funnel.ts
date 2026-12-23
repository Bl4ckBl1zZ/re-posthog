import type { BreakdownValue, FunnelStep, FunnelStepsResult } from './types'
import { breakdownLabel } from './core/format'
import { hasBreakdown, seriesKey, slots } from './series/trends'

export interface FunnelBar {
  count: number
  /** Those of the last step before that is not optional, who could come to this one. */
  base: number
  /** Of these, who did not come. Nobody drops out at an optional step. */
  dropped: number
  /** Share of the first step, 0 to 1. */
  fromFirst: number
  /** Share of the previous step. The first step has 1. */
  fromPrevious: number
  average: number | null
  median: number | null
}

export interface FunnelGroup {
  /** Shared by the periods of a value; see `seriesKey`. */
  key: string
  label: string
  previous: boolean
  breakdown_value: BreakdownValue | undefined
  slot: number
  steps: FunnelBar[]
}

export interface Funnel {
  names: string[]
  /** With a comparison, each value is followed by its previous period. */
  groups: FunnelGroup[]
}

/** Turns the flat and the nested result into the same groups, with rates. `optional`: places of steps that can be left out. */
export function readFunnel(results: FunnelStepsResult, optional: readonly number[] = []): Funnel {
  const isPrevious = ({ compare_label }: FunnelStep) => compare_label === 'previous'
  let lists: FunnelStep[][]
  if (Array.isArray(results[0])) lists = (results as FunnelStep[][]).filter(({ length }) => length > 0)
  else {
    const steps = results as FunnelStep[]
    lists = [steps.filter((step) => !isPrevious(step)), steps.filter(isPrevious)].filter(({ length }) => length > 0)
  }
  const broken = hasBreakdown(lists.map((steps) => steps[0]!))
  const named = lists.map((steps) => {
    const sorted = steps.toSorted((a, b) => a.order - b.order)
    const { breakdown_value } = sorted[0]!
    return { order: 0, label: '', breakdown_value: breakdown_value ?? null, steps: sorted, previous: isPrevious(sorted[0]!) }
  })
  const slot = slots(named)
  const groups = named
    .map((group, index) => ({ ...group, slot: slot[index]! }))
    .sort((a, b) => a.slot - b.slot || Number(a.previous) - Number(b.previous))
  return {
    names: (groups[0]?.steps ?? []).map(({ custom_name, name }, index) => `${custom_name || name || 'All events'}${optional.includes(index) ? ' (optional)' : ''}`),
    groups: groups.map(({ steps, slot, previous, breakdown_value, ...rest }) => {
      return {
        key: seriesKey({ ...rest, breakdown_value }),
        label: broken ? breakdownLabel(steps[0]!.breakdown ?? breakdown_value) : 'All',
        previous,
        breakdown_value: broken ? breakdown_value : undefined,
        slot,
        steps: steps.map((step, index) => {
          const first = steps[0]!.count
          const required = steps.findLastIndex((_, place) => place < index && !optional.includes(place))
          const base = index ? steps[Math.max(0, required)]!.count : step.count
          return {
            count: step.count,
            base,
            // Steps in any order can grow, and nobody dropped out then.
            dropped: optional.includes(index) ? 0 : Math.max(0, base - step.count),
            fromFirst: first ? step.count / first : 0,
            fromPrevious: base ? step.count / base : 0,
            average: step.average_conversion_time,
            median: step.median_conversion_time,
          }
        }),
      }
    }),
  }
}
