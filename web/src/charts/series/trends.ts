import type { BreakdownValue, ResultLook } from '../types'
import { breakdownLabel } from '../core/format'
import type { ChartSeries } from './layout'

interface Named {
  label: string
  custom_name?: string | null
  order?: number
  breakdown_value?: BreakdownValue
  compare_label?: 'current' | 'previous'
  look?: ResultLook
}

/** PostHog sends a single breakdown as "Chrome" in some results and as ["Chrome"] in others. */
export const single = (value: BreakdownValue | undefined): BreakdownValue =>
  Array.isArray(value) && value.length === 1 ? value[0]! : (value ?? null)

/**
 * Identifies a series, the same in every chart, so that hidden series can be kept
 * when the chart type changes. A series and its previous period share it.
 */
export function seriesKey({ order, label, breakdown_value }: Partial<Named>): string {
  return JSON.stringify([order ?? label ?? 0, single(breakdown_value)])
}

/**
 * A fixed look per series, from its place in the full result. Hiding a series
 * does not change the others, and a previous period looks like its current one.
 */
export function slots(results: readonly Named[]): number[] {
  const known = new Map<string, number>()
  return results.map((result) => {
    const key = seriesKey(result)
    if (!known.has(key)) known.set(key, known.size)
    return result.look?.slot ?? known.get(key)!
  })
}

/** Without a breakdown, values are absent or all null. */
export const hasBreakdown = (results: readonly { breakdown_value?: BreakdownValue }[]) =>
  results.some(({ breakdown_value }) => breakdown_value !== undefined && breakdown_value !== null)

export const queryKey = ({ order, label }: Named) => String(order ?? label)

interface Split {
  /** Name of the whole series; null when the label only holds the value. */
  name: string | null
  value: string
}

const JOIN = ' - '

/**
 * Takes a label apart. PostHog writes "Chrome", or with several series
 * "$pageview - Chrome". For cohorts `breakdown_value` is an id, and only the label
 * has the name.
 */
function split(result: Named, results: readonly Named[], several: boolean): Split {
  const { label, breakdown_value } = result
  const raw = Array.isArray(breakdown_value) ? breakdown_value.join('::') : String(breakdown_value)
  const value = breakdownLabel(breakdown_value)
  if (label === raw) return { name: null, value }
  if (label.endsWith(JOIN + raw)) return { name: label.slice(0, -raw.length - JOIN.length), value }
  if (typeof breakdown_value !== 'number' && breakdown_value !== 'all') return { name: label, value }
  // A formula's label has no cohort in it, so only the id tells its rows apart.
  const siblings = results.filter((one) => queryKey(one) === queryKey(result))
  if (siblings.some((one) => one.breakdown_value !== breakdown_value && one.label === label)) {
    return { name: label, value }
  }
  if (!several) return { name: null, value: label }
  // The same cohort ends the label of every series.
  const same = results.filter((one) => one.breakdown_value === breakdown_value)
  for (let at = label.indexOf(JOIN); at >= 0; at = label.indexOf(JOIN, at + 1)) {
    if (same.every((one) => one.label.endsWith(label.slice(at)))) {
      return { name: label.slice(0, at), value: label.slice(at + JOIN.length) }
    }
  }
  return { name: label, value }
}

interface SeriesNames {
  /** Per result. */
  labels: string[]
  /** Per whole series, by `queryKey`, in order. */
  queries: Map<string, string>
}

export function seriesNames(results: readonly Named[]): SeriesNames {
  const groups = new Map<string, Named[]>()
  for (const result of results) {
    const key = queryKey(result)
    groups.set(key, [...(groups.get(key) ?? []), result])
  }
  const several = groups.size > 1
  const broken = hasBreakdown(results)
  const parts = new Map<Named, Split>()
  const queries = new Map<string, string>()
  for (const [key, members] of groups) {
    for (const member of members) {
      parts.set(member, broken ? split(member, results, several) : { name: member.label, value: '' })
    }
    const custom = members.find(({ custom_name }) => custom_name)?.custom_name
    const name = members.map((member) => parts.get(member)!.name).find((own) => own !== null)
    queries.set(key, custom || (name ?? 'Value'))
  }
  // The same event twice, for example with different filters.
  const names = [...queries.values()]
  ;[...queries].forEach(([key, name], index) => {
    if (names.filter((other) => other === name).length > 1) queries.set(key, `${name} (${letters(index)})`)
  })
  return {
    queries,
    labels: results.map((result) => {
      if (result.look?.label) return result.look.label
      const name = queries.get(queryKey(result))!
      const { value } = parts.get(result)!
      return !broken ? name : several ? `${name} · ${value}` : value
    }),
  }
}

/** A to Z, then AA. */
function letters(index: number): string {
  const last = String.fromCharCode(65 + (index % 26))
  return index < 26 ? last : letters(Math.floor(index / 26) - 1) + last
}

export const seriesLabels = (results: readonly Named[]) => seriesNames(results).labels

export function toSeries(results: readonly (Named & { data: readonly (number | null)[] })[]): ChartSeries[] {
  const slot = slots(results)
  const label = seriesLabels(results)
  return results.map((result, index) => ({
    key: seriesKey(result),
    label: label[index]!,
    slot: slot[index]!,
    data: result.data,
    previous: result.compare_label === 'previous',
    ...(result.look?.axis !== undefined && { axis: result.look.axis }),
  }))
}

/** Running total. A gap adds nothing, and stays a gap unless `hold` keeps the level. */
export function cumulate(data: readonly (number | null)[], hold = false): (number | null)[] {
  let total = 0
  return data.map((value) => (value === null ? (hold ? total : null) : (total += value)))
}

/** The straight line closest to the first `complete` values, over all periods. Counts have no trend below 0. */
export function trendLine(data: readonly (number | null)[], complete: number): (number | null)[] {
  const points = data.slice(0, complete).flatMap((value, index) => (value === null ? [] : [[index, value] as const]))
  if (points.length < 2) return data.map(() => null)
  const middle = points.reduce((sum, [index]) => sum + index, 0) / points.length
  const mean = points.reduce((sum, [, value]) => sum + value, 0) / points.length
  const spread = points.reduce((sum, [index]) => sum + (index - middle) ** 2, 0)
  const slope = points.reduce((sum, [index, value]) => sum + (index - middle) * (value - mean), 0) / spread
  const lowest = points.some(([, value]) => value < 0) ? -Infinity : 0
  return data.map((_, index) => {
    const value = mean + slope * (index - middle)
    return value < lowest ? null : value
  })
}

/** The mean of each value and those before it, as soon as there are `window` of them. */
export function movingAverage(data: readonly (number | null)[], window: number): (number | null)[] {
  return data.map((_, index) => {
    const part = data.slice(Math.max(0, index + 1 - window), index + 1)
    if (part.length < window || part.includes(null)) return null
    return (part as number[]).reduce((sum, value) => sum + value, 0) / window
  })
}

const MOST_AXES = 4

/**
 * An axis for each result, so that small values can be read next to large ones: those of a similar
 * size share one. They part where the largest values are ten times apart or more, as in PostHog.
 */
export function axesBySize(results: readonly { data: readonly (number | null)[] }[]): number[] {
  const size = results.map(({ data }) => Math.log10(data.reduce<number>((most, value) => Math.max(most, Math.abs(value ?? 0)), 0)))
  const sorted = [...results.keys()].filter((index) => size[index] !== -Infinity).sort((a, b) => size[a]! - size[b]!)
  const cuts = sorted
    .map((index, at) => ({ at, gap: at === 0 ? 0 : size[index]! - size[sorted[at - 1]!]! }))
    .filter(({ gap }) => gap >= 1)
    .sort((a, b) => b.gap - a.gap)
    .slice(0, MOST_AXES - 1)
    .map(({ at }) => at)
  const groups = results.map(() => 0)
  sorted.forEach((index, at) => (groups[index] = cuts.filter((cut) => cut <= at).length))
  // The first result has the axis on the left.
  const order = [...new Set(groups)]
  return groups.map((group) => order.indexOf(group))
}
