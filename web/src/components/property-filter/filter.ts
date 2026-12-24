import { propertyLabel } from '@/lib/labels'

import { OPERATORS, type PropertyOperator } from './operators'

export type FilterValue = string | number | boolean | null | (string | number | boolean)[]

interface BaseFilter {
  key: string
  operator: PropertyOperator
  value?: FilterValue
}

export interface CohortFilter {
  type: 'cohort'
  key: 'id'
  /** Id of the cohort. `null` until one is picked. */
  value: number | null
  operator: 'in' | 'not_in'
  cohort_name?: string
}

/**
 * One condition, stored as PostHog does, so saved filters work unchanged. Kinds that the
 * editor cannot change are shown and kept as they are.
 */
export type PropertyFilter =
  /** `feature` is the value that a flag had in the event, with `$feature/` before its key. */
  | (BaseFilter & { type: 'event' | 'person' | 'session' | 'feature' | 'element' | 'event_metadata' | 'recording' | 'log_entry' })
  | (BaseFilter & { type: 'group'; group_type_index: number })
  | CohortFilter
  /** Depends on another flag. The key is the id of that flag. */
  | (BaseFilter & { type: 'flag'; label?: string })
  | OtherFilter

/** `hogql` has the whole condition in its key, so it has no operator. */
export interface OtherFilter {
  type: 'hogql' | 'person_metadata'
  key: string
  operator?: string
  value?: unknown
}

export type FilterType = Exclude<PropertyFilter['type'], 'person_metadata'>

const EDITABLE: readonly string[] = [
  ...['event', 'person', 'session', 'group', 'cohort', 'flag'],
  ...['feature', 'element', 'event_metadata', 'recording', 'log_entry'],
]

/** Also false for an operator that this app does not know. */
export function isEditable(filter: PropertyFilter): filter is Exclude<PropertyFilter, OtherFilter> {
  const isKnown = !filter.operator || Object.hasOwn(OPERATORS, filter.operator)
  return isKnown && EDITABLE.includes(filter.type)
}

/** Filters that were saved through the API can lack the operator. */
export function operatorOf({ type, operator }: { type: string; operator?: PropertyOperator }): PropertyOperator {
  return operator || (type === 'cohort' ? 'in' : type === 'flag' ? 'flag_evaluates_to' : 'exact')
}

/** False while something is missing. Leave those out of queries. */
export function isComplete(filter: PropertyFilter): boolean {
  if (!isEditable(filter)) return filter.type !== 'hogql' || filter.key.trim() !== ''
  if (filter.key === '') return false
  const { input } = OPERATORS[operatorOf(filter)]
  if (input === 'none') return true
  const { value } = filter
  if (value === undefined || value === null) return false
  // "Is empty" is a condition too. In the other boxes it only means that nothing was typed.
  if (value === '') return input === 'many'
  if (!Array.isArray(value)) return true
  return input === 'range' ? value.length === 2 && value.every((part) => part !== '') : value.length > 0
}

/** Keeps the value when the new operator takes the same kind, and starts fresh otherwise. */
export function withOperator<F extends BaseFilter & { type: string }>(filter: F, operator: PropertyOperator): F {
  const before = OPERATORS[operatorOf(filter)].input
  const after = OPERATORS[operator].input
  if (before === after) return { ...filter, operator }
  const { value, ...rest } = filter
  const next = { ...rest, operator } as F
  const single = Array.isArray(value) ? (value.length === 1 ? value[0] : undefined) : value
  if (single === undefined || single === null || single === '') return next
  if (after === 'many') return { ...next, value: [single] }
  if (after === 'text') return { ...next, value: String(single) }
  if (after === 'number' && Number.isFinite(Number(single))) return { ...next, value: Number(single) }
  return next
}

function showValue(value: unknown): string {
  if (Array.isArray(value)) return value.map(showValue).join(' or ')
  if (value === '') return '(empty)'
  return typeof value === 'string' ? value : JSON.stringify(value)
}

/** One line of text, for lists, tooltips and screen readers. */
export function describeFilter(filter: PropertyFilter): string {
  if (filter.type === 'cohort') {
    const name = filter.cohort_name ?? `cohort ${filter.value ?? '?'}`
    return `person is ${filter.operator === 'not_in' ? 'not ' : ''}in ${name}`
  }
  const name = filter.type === 'flag' ? (filter.label ?? `flag ${filter.key}`) : propertyLabel(filter.key, filter.type)
  if (!isEditable(filter)) {
    return [name, filter.operator, filter.value].filter((part) => part !== undefined).map(showValue).join(' ')
  }
  const { label, input } = OPERATORS[operatorOf(filter)]
  if (input === 'none') return `${name} ${label}`
  if (input === 'range' && Array.isArray(filter.value)) return `${name} ${label} ${filter.value.join(' and ')}`
  return `${name} ${label} ${showValue(filter.value ?? '?')}`
}
