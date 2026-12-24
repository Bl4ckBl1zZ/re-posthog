/** The colours, names and axes that somebody gave to single results, stored as PostHog does. */
import { axesBySize, type BreakdownValue, type ResultLook, seriesKey, type TrendResult } from '@/charts'

import { colorLook } from '@/features/sql/looks'

import { displayOf, formulasOf, type InsightQuery, type TrendsFilter, without } from './query'

export interface Customization {
  assignmentBy?: string | undefined
  /** `preset-1` to `preset-15`. */
  color?: string | undefined
  /** Any colour, in place of `color`. */
  customColor?: string | undefined
  hidden?: boolean | undefined
  /** Only for results that are found by their value. */
  label?: string | undefined
  yAxisPosition?: string | undefined
  [key: string]: unknown
}

/** What holds the looks of single results. Stickiness has them in a filter of its own. */
export const lookFilter = (query: InsightQuery): Looked => (query.kind === 'StickinessQuery' ? query.stickinessFilter : query.trendsFilter) ?? {}
type Looked = Pick<TrendsFilter, 'formula' | 'formulas' | 'formulaNodes' | 'resultCustomizationBy' | 'showMultipleYAxes'> & { resultCustomizations?: unknown; [key: string]: unknown }
const withLookFilter = (query: InsightQuery, filter: Looked): InsightQuery =>
  query.kind === 'StickinessQuery' ? { ...query, stickinessFilter: filter } : { ...query, trendsFilter: filter }
/** The kind of chart of either. */
export const shownAs = (query: InsightQuery): string => (query.kind === 'StickinessQuery' ? query.stickinessFilter?.display || 'ActionsLineGraph' : displayOf(query))

type Named = Pick<TrendResult, 'order' | 'label' | 'breakdown_value' | 'compare_label'>

const STACKED = ['ActionsAreaGraph', 'ActionsBar', 'ActionsStackedBar']
export const isStacked = (display: string): boolean => STACKED.includes(display)

/** By its place in the list, or by what it is: its series and breakdown value. */
export const isByPosition = ({ resultCustomizationBy }: Looked): boolean => resultCustomizationBy === 'position'

/** Places in the list. A result of the period before has that of the current one. */
function positionsOf(results: readonly Named[]): number[] {
  const known = new Map<string, number>()
  // A breakdown can mix the series, but those of the first series count first.
  for (const result of results.toSorted((a, b) => (a.order ?? 0) - (b.order ?? 0))) {
    const key = seriesKey(result)
    if (!known.has(key)) known.set(key, known.size)
  }
  return results.map((result) => known.get(seriesKey(result))!)
}

/** What each result is stored under. */
function keysOf(query: InsightQuery, results: readonly Named[]): string[] {
  const filter = lookFilter(query)
  const positions = positionsOf(results)
  if (isByPosition(filter)) return positions.map(String)
  const isFormula = formulasOf(filter).length > 0
  return results.map(({ order, breakdown_value: value }, index) => {
    const position = positions[index]!
    const series = isFormula ? (position > 0 ? `formula${position + 1}` : 'formula') : (order ?? 0)
    // PostHog leaves the breakdown out if there is none, and always writes a list.
    const breakdown = value === undefined || value === null ? undefined : [value].flat()
    return JSON.stringify({ series, breakdown_value: breakdown as BreakdownValue | undefined })
  })
}

const storedIn = ({ resultCustomizations }: Looked): Record<string, Customization> =>
  typeof resultCustomizations === 'object' && resultCustomizations !== null ? (resultCustomizations as Record<string, Customization>) : {}

/** What was chosen for each result. */
export function customizationsOf(query: InsightQuery, results: readonly Named[]): Customization[] {
  const stored = storedIn(lookFilter(query))
  return keysOf(query, results).map((key) => (Object.hasOwn(stored, key) ? (stored[key] ?? {}) : {}))
}

/** The same query with other choices for one result. `undefined` takes a choice back. */
export function customize(query: InsightQuery, results: readonly Named[], index: number, changes: Customization): InsightQuery {
  const filter = lookFilter(query)
  const key = keysOf(query, results)[index]!
  const { [key]: before, ...others } = storedIn(filter)
  const { assignmentBy: _by, ...next } = without({ ...before, ...changes })
  if (Object.keys(next).length > 0) others[key] = { assignmentBy: isByPosition(filter) ? 'position' : 'value', ...next }
  const resultCustomizations = Object.keys(others).length > 0 ? others : undefined
  return withLookFilter(query, without({ ...filter, resultCustomizations }))
}

/** Finds results in the other way from now on. Those that are shown keep their look, except for names by position. */
export function customizeBy(query: InsightQuery, results: readonly Named[], by: 'value' | 'position'): InsightQuery {
  const chosen = customizationsOf(query, results)
  const { resultCustomizations: _old, ...filter } = lookFilter(query)
  const empty = withLookFilter(query, { ...filter, resultCustomizationBy: by })
  return chosen.reduce(
    (next, { label, ...rest }, index) => customize(next, results, index, by === 'position' ? rest : without({ ...rest, label })),
    empty,
  )
}

/**
 * Where each colour of PostHog's own theme is among ours: blue, purple, teal, magenta, red, brown,
 * green, light blue, pink, navy, turquoise, dark orange, yellow, lilac, light teal. So what somebody
 * made red stays red. From 8 on it is the same colour with a dash or a texture.
 */
const PLACES = [0, 6, 2, 4, 7, 9, 5, 8, 12, 16, 10, 1, 3, 14, 18]

/** The slot of a colour in the charts. In a theme of somebody's own it is the place in the theme. */
export function slotOf(color: string | undefined, hasOwnTheme = false): number | undefined {
  const number = Number(/^preset-(\d+)$/.exec(color ?? '')?.[1])
  if (!(number >= 1)) return undefined
  return hasOwnTheme ? number - 1 : PLACES[(number - 1) % PLACES.length]
}

/** The other way round, for the slots that people can choose. */
export const presetOf = (slot: number, hasOwnTheme = false): string => `preset-${(hasOwnTheme ? slot : PLACES.indexOf(slot)) + 1}`

/** Results of trends and of stickiness. */
type Looking = Named & { data: readonly (number | null)[] }

/** An axis for each result, or `undefined` when all are on one. */
function axesOf(query: InsightQuery, results: readonly Looking[], chosen: Customization[]): number[] | undefined {
  if (isStacked(shownAs(query))) return undefined
  const isRight = chosen.map(({ yAxisPosition }) => yAxisPosition === 'right')
  if (chosen.some(({ yAxisPosition }) => yAxisPosition === 'left' || yAxisPosition === 'right')) {
    return isRight.every(Boolean) ? undefined : isRight.map(Number)
  }
  if (lookFilter(query).showMultipleYAxes !== true) return undefined
  // Both periods of a series are on the same axis.
  const positions = positionsOf(results)
  const series = [...new Set(positions)].map((position) => ({ data: results.flatMap(({ data }, index) => (positions[index] === position ? data : [])) }))
  const axes = axesBySize(series)
  return positions.map((position) => axes[position]!)
}

/** The results with the looks that were chosen for them. `slotsAround` are those of the dashboard, which count more. */
export function withLooks<Result extends Looking>(
  query: InsightQuery,
  results: readonly Result[],
  hasOwnTheme = false,
  slotsAround?: (chosen: (number | undefined)[]) => number[] | undefined,
): Result[] {
  const chosen = customizationsOf(query, results)
  const own = chosen.map(({ color }) => slotOf(color, hasOwnTheme))
  const slots = slotsAround?.(own) ?? own
  const axes = axesOf(query, results, chosen)
  return results.map((result, index) => {
    const { customColor, label } = chosen[index]!
    const look = without({ slot: slots[index], ...colorLook(customColor), label: label || undefined, axis: axes?.[index] }) as ResultLook
    return Object.keys(look).length > 0 ? { ...result, look } : result
  })
}

/** Keys of the charts for the results that are hidden at first. */
export function hiddenOf(query: InsightQuery, results: readonly Named[]): string[] {
  const chosen = customizationsOf(query, results)
  const keys = results.map(seriesKey)
  // One alone has no box to tick.
  if (new Set(keys).size < 2) return []
  return [...new Set(keys.filter((_, index) => chosen[index]!.hidden === true))]
}

/** Shows or hides results, by their keys in the charts, and keeps that in the insight. */
export function withHidden(query: InsightQuery, results: readonly Named[], hidden: ReadonlySet<string>): InsightQuery {
  const seen = new Set<string>()
  return results.reduce((next, result, index) => {
    const key = seriesKey(result)
    if (seen.has(key)) return next
    seen.add(key)
    const isHidden = customizationsOf(next, results)[index]!.hidden === true
    return isHidden === hidden.has(key) ? next : customize(next, results, index, { hidden: hidden.has(key) || undefined })
  }, query)
}
