import { eventLabel } from '@/lib/labels'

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

/** Several events as one series. As in PostHog, what is counted stands on it and on each of its events. */
export interface GroupNode<Node = SeriesNode> extends Common {
  kind: 'GroupNode'
  /** The server knows only `OR`. */
  operator?: string
  nodes: Node[]
  /** The names of its events. Stored ones can lack `nodes`, which then is a series that cannot run. */
  name?: string
  /** Such as `optionalInFunnel`. */
  [key: string]: unknown
}

/** Kinds that the editor shows and keeps, but cannot change. */
export interface OtherNode {
  kind: 'DataWarehouseNode'
  custom_name?: string
  name?: string
  [key: string]: unknown
}

/** One entry of `series` in a query, as PostHog stores it. */
export type SeriesNode = EventsNode | ActionsNode | GroupNode | OtherNode

export const isEditableSeries = (node: SeriesNode): node is EventsNode | ActionsNode =>
  node.kind === 'EventsNode' || node.kind === 'ActionsNode'

export type EventGroup = GroupNode<EventsNode | ActionsNode>

/** Several events that the editor can change. Others, such as tables, are only shown. */
export const isEventGroup = (node: SeriesNode): node is EventGroup =>
  node.kind === 'GroupNode' && (node.operator ?? 'OR') === 'OR' && !!node.nodes?.length && node.nodes.every(isEditableSeries)

/** A series whose measure, filters and events can be changed. */
export type MeasuredNode = EventsNode | ActionsNode | EventGroup
export const isMeasured = (node: SeriesNode): node is MeasuredNode => isEditableSeries(node) || isEventGroup(node)

const MEASURE = ['math', 'math_property', 'math_property_type', 'math_hogql', 'math_group_type_index'] as const

function measureOf(node: Measure): Measure {
  return Object.fromEntries(MEASURE.flatMap((key) => (node[key] === undefined ? [] : [[key, node[key]]])))
}

/** Sets the events of a group. One event alone is no group any more, but keeps the measure and the name. */
export function withEvents(group: EventGroup, nodes: (EventsNode | ActionsNode)[]): MeasuredNode {
  const [only] = nodes
  if (nodes.length !== 1 || !only) return { ...group, nodes, name: nodes.map(entityName).join(', ') }
  const { kind: _kind, operator: _operator, nodes: _nodes, name: _name, properties = [], ...kept } = group
  const filters = [...(only.properties ?? []), ...properties]
  return { ...kept, ...only, ...(filters.length > 0 && { properties: filters }) }
}

/** Counts another event in the same series. */
export function combine(node: MeasuredNode, added: EventsNode | ActionsNode): EventGroup {
  if (isEventGroup(node)) {
    const nodes = [...node.nodes, { ...added, ...measureOf(node) }]
    return { ...node, nodes, name: nodes.map(entityName).join(', ') }
  }
  const { kind: _kind, custom_name, properties: _filters, name: _name, ...rest } = node
  const { event: _event, id: _id, ...shared } = { event: undefined, id: undefined, ...rest }
  const { custom_name: _own, ...first } = node
  const group: EventGroup = { ...shared, kind: 'GroupNode', operator: 'OR', nodes: [first], ...(custom_name && { custom_name }) }
  return combine(group, added)
}

/** The raw name, as it is stored and as the server gives it back. For showing it there is `entityLabel`. */
export function entityName(node: SeriesNode): string {
  if (node.kind === 'EventsNode') return node.event ?? 'All events'
  if (node.kind === 'ActionsNode') return node.name ?? `Action ${node.id}`
  if (node.kind === 'GroupNode') return node.nodes?.map(entityName).join(', ') || node.name || 'Several events'
  return node.name ?? 'Data warehouse'
}

/** What the series is called, without a name that someone gave it. */
export function entityLabel(node: SeriesNode): string {
  if (node.kind === 'EventsNode') return node.event === null ? 'All events' : eventLabel(node.event)
  if (node.kind === 'GroupNode') return node.nodes?.map(entityLabel).join(', ') || node.name || 'Several events'
  return entityName(node)
}

/** For showing: the name that someone gave it, or the readable one of its event. */
export const seriesName = (node: SeriesNode): string => node.custom_name || entityLabel(node)

/** The events of a series, to offer only properties that they have. Nothing if any event counts. */
export function eventNamesOf(node: SeriesNode): string[] {
  if (node.kind === 'EventsNode') return node.event === null ? [] : [node.event]
  if (node.kind !== 'GroupNode') return []
  const names = (node.nodes ?? []).map(eventNamesOf)
  return names.some((one) => one.length === 0) ? [] : [...new Set(names.flat())]
}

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
export function withMath<N extends MeasuredNode>(node: N, value: string): N {
  if (isEventGroup(node)) {
    const { nodes, ...group } = node
    return { ...changeMath(group as Measure, value), nodes: nodes.map((one) => changeMath(one, value)) } as N
  }
  return changeMath(node, value)
}

/** Sets a part of the measure, such as its property. */
export function withMeasure<N extends MeasuredNode>(node: N, part: Measure): N {
  return isEventGroup(node) ? { ...node, ...part, nodes: node.nodes.map((one) => ({ ...one, ...part })) } : { ...node, ...part }
}

function changeMath<N extends Measure>(node: N, value: string): N {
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
  if (!isMeasured(node)) return true
  if (PROPERTY.some(({ value }) => value === node.math)) return Boolean(node.math_property)
  return node.math !== 'hogql' || Boolean(node.math_hogql?.trim())
}

/** For sending: without filters that are not finished. */
export const completeSeries = (series: readonly SeriesNode[]): SeriesNode[] =>
  series.map((node) => {
    if (!isMeasured(node)) return node
    const next = node.properties ? { ...node, properties: node.properties.filter(isComplete) } : node
    return isEventGroup(next) ? { ...next, nodes: completeSeries(next.nodes) } : next
  })
