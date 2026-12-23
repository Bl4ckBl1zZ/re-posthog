import { isComplete, type PropertyFilter } from '../property-filter/filter'

interface Measure {
  /** Missing means the count of events. */
  math?: string
  math_property?: string
  math_property_type?: string
  math_hogql?: string
  math_group_type_index?: number
}

interface Common extends Measure {
  /** Given by a person. Wins over the name of the event. */
  custom_name?: string | null
  properties?: PropertyFilter[]
}

/** `event: null` stands for all events. */
export interface EventsNode extends Common {
  kind: 'EventsNode'
  event: string | null
  name?: string
}

export interface ActionsNode extends Common {
  kind: 'ActionsNode'
  id: number
  name?: string
}

/** Kinds that the editor shows and keeps, but cannot change. */
export interface OtherNode {
  kind: 'GroupNode' | 'DataWarehouseNode'
  custom_name?: string
  name?: string
  [key: string]: unknown
}

/** One entry of `series` in a query, as PostHog stores it. */
export type SeriesNode = EventsNode | ActionsNode | OtherNode

export const isEditableSeries = (node: SeriesNode): node is EventsNode | ActionsNode =>
  node.kind === 'EventsNode' || node.kind === 'ActionsNode'

/** What the series is called, without a name that someone gave it. */
export function entityName(node: SeriesNode): string {
  if (node.kind === 'EventsNode') return node.event ?? 'All events'
  if (node.kind === 'ActionsNode') return node.name ?? `Action ${node.id}`
  return node.name ?? (node.kind === 'GroupNode' ? 'Several events' : 'Data warehouse')
}

export const seriesName = (node: SeriesNode): string => node.custom_name || entityName(node)

/** A, B, ... Z, AA, as in formulas. */
export function seriesLetter(index: number): string {
  const letter = String.fromCharCode(65 + (index % 26))
  return index < 26 ? letter : seriesLetter(Math.floor(index / 26) - 1) + letter
}

export interface MathOption {
  value: string
  label: string
  group: string
  /** What else has to be picked. */
  needs?: 'property' | 'hogql'
}

const option = (group: string, needs?: MathOption['needs']) => (value: string, label: string): MathOption => ({
  value,
  label,
  group,
  ...(needs && { needs }),
})
const count = option('Count')
const actor = option('Events per person')
const property = option('Value of a property', 'property')

/** Values of `math`, by PostHog's names. */
const TOTALS: MathOption[] = [
  count('total', 'Total count'),
  count('dau', 'Unique persons'),
  count('unique_session', 'Unique sessions'),
]
const ACTIVE: MathOption[] = [count('weekly_active', 'Weekly active persons'), count('monthly_active', 'Monthly active persons')]
const FIRST: MathOption[] = [
  count('first_time_for_user', 'First time for the person'),
  count('first_matching_event_for_user', 'First matching event of the person'),
]
const PROPERTY: MathOption[] = [
  property('avg', 'Average'),
  property('sum', 'Sum'),
  property('min', 'Minimum'),
  property('max', 'Maximum'),
  property('median', 'Median'),
  property('p75', '75th percentile'),
  property('p90', '90th percentile'),
  property('p95', '95th percentile'),
  property('p99', '99th percentile'),
]
const PER_PERSON: MathOption[] = [
  actor('avg_count_per_actor', 'Average count'),
  actor('min_count_per_actor', 'Minimum count'),
  actor('max_count_per_actor', 'Maximum count'),
  actor('median_count_per_actor', 'Median count'),
  actor('p75_count_per_actor', '75th percentile of the count'),
  actor('p90_count_per_actor', '90th percentile of the count'),
  actor('p95_count_per_actor', '95th percentile of the count'),
  actor('p99_count_per_actor', '99th percentile of the count'),
]
const HOGQL: MathOption = { value: 'hogql', label: 'SQL expression', group: 'Other', needs: 'hogql' }

export type MathSet = 'trends' | 'stickiness' | 'funnel' | 'none'

/** What can be counted. `groups` are the kinds of group of the project. */
export function mathOptions(set: MathSet, groups: readonly { index: number; plural: string }[]): MathOption[] {
  const unique = groups.map(({ index, plural }) => count(`unique_group:${index}`, `Unique ${plural.toLowerCase()}`))
  switch (set) {
    case 'trends':
      return [...TOTALS, ...unique, ...ACTIVE, ...FIRST, ...PER_PERSON, ...PROPERTY, HOGQL]
    case 'stickiness':
      return [count('dau', 'Unique persons'), ...unique, HOGQL]
    case 'funnel':
      return [
        count('total', 'Any time'),
        count('first_time_for_user', 'First time for the person'),
        count('first_time_for_user_with_filters', 'First time that matches the filters'),
      ]
    case 'none':
      return []
  }
}

export function mathValue(node: Measure): string {
  if (node.math === 'unique_group') return `unique_group:${node.math_group_type_index ?? 0}`
  return node.math ?? 'total'
}

/** Sets what is counted and drops what belonged to the last choice. */
export function withMath<N extends EventsNode | ActionsNode>(node: N, value: string): N {
  const { math, math_property, math_property_type, math_hogql, math_group_type_index: _index, ...rest } = node
  const needs = (name: string | undefined) => [...PROPERTY, HOGQL].find((item) => item.value === name)?.needs
  const next = { ...rest } as N
  if (value === 'total') return next
  const [name = value, group] = value.split(':')
  next.math = name
  if (group !== undefined) next.math_group_type_index = Number(group)
  // From the average to the sum of the same property.
  if (needs(name) === 'property' && needs(math) === 'property' && math_property !== undefined) {
    next.math_property = math_property
    if (math_property_type !== undefined) next.math_property_type = math_property_type
  }
  if (name === 'hogql') next.math_hogql = math_hogql ?? ''
  return next
}

/** False while something is missing, such as the property of an average. */
export function isSeriesComplete(node: SeriesNode): boolean {
  if (!isEditableSeries(node)) return true
  if (PROPERTY.some(({ value }) => value === node.math)) return Boolean(node.math_property)
  return node.math !== 'hogql' || Boolean(node.math_hogql?.trim())
}

/** For sending: without filters that are not finished. */
export const completeSeries = (series: readonly SeriesNode[]): SeriesNode[] =>
  series.map((node) =>
    isEditableSeries(node) && node.properties ? { ...node, properties: node.properties.filter(isComplete) } : node,
  )
