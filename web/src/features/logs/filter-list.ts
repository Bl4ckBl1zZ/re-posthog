import type { AttributeFilter, FilterType } from './api'

export const OPERATORS = [
  { value: 'exact', label: 'is' },
  { value: 'is_not', label: 'is not' },
  { value: 'icontains', label: 'contains' },
  { value: 'not_icontains', label: 'does not contain' },
  { value: 'regex', label: 'matches regex' },
  { value: 'not_regex', label: 'does not match regex' },
  { value: 'gt', label: 'greater than' },
  { value: 'gte', label: 'greater than or equal' },
  { value: 'lt', label: 'less than' },
  { value: 'lte', label: 'less than or equal' },
  { value: 'is_set', label: 'is set' },
  { value: 'is_not_set', label: 'is not set' },
] as const
export type Operator = (typeof OPERATORS)[number]['value']

export const withoutValue = (operator: string) => operator === 'is_set' || operator === 'is_not_set'
export const withList = (operator: string) => operator === 'exact' || operator === 'is_not'

export const describe = ({ key, operator, value = [] }: AttributeFilter) => {
  const name = OPERATORS.find((known) => known.value === operator)?.label ?? operator
  return withoutValue(operator) ? `${key} ${name}` : `${key} ${name} ${value.join(', ')}`
}

const isSame = (a: { key: string; type: FilterType }, b: { key: string; type: FilterType }) => a.key === b.key && a.type === b.type

/** Without a value of a filter that has a list. The filter goes with its last value. */
function without(filters: readonly AttributeFilter[], { key, type, operator, value = [] }: AttributeFilter): AttributeFilter[] {
  return filters.flatMap((filter) => {
    if (!isSame(filter, { key, type }) || filter.operator !== operator) return [filter]
    const left = (filter.value ?? []).filter((one) => !value.includes(one))
    return left.length > 0 ? [{ ...filter, value: left }] : []
  })
}

/**
 * Adds a filter. Values of the same key join the list that is there, and a value that was left out is no longer
 * when it is asked for, and the other way round: both together find nothing.
 */
export function withFilter(filters: readonly AttributeFilter[], added: AttributeFilter): AttributeFilter[] {
  if (!withList(added.operator)) {
    const isThere = filters.some((one) => describe(one) === describe(added) && one.type === added.type)
    return isThere ? [...filters] : [...filters, added]
  }
  const opposite = added.operator === 'exact' ? 'is_not' : 'exact'
  const rest = without(filters, { ...added, operator: opposite })
  const index = rest.findIndex((one) => isSame(one, added) && one.operator === added.operator)
  if (index < 0) return [...rest, added]
  return rest.map((one, at) => (at === index ? { ...one, value: [...new Set([...(one.value ?? []), ...(added.value ?? [])])] } : one))
}

export type Choice = 'include' | 'exclude' | undefined

/** Whether a value is asked for, left out, or neither. */
export function choiceOf(filters: readonly AttributeFilter[], key: string, type: FilterType, value: string): Choice {
  for (const filter of filters) {
    if (!isSame(filter, { key, type }) || !filter.value?.includes(value)) continue
    if (filter.operator === 'exact') return 'include'
    if (filter.operator === 'is_not') return 'exclude'
  }
  return undefined
}

/** A click on a value goes from neither to asked for, to left out, and back. */
export function cycle(filters: readonly AttributeFilter[], key: string, type: FilterType, value: string): AttributeFilter[] {
  const one = { key, type, value: [value] }
  const now = choiceOf(filters, key, type, value)
  if (now === undefined) return withFilter(filters, { ...one, operator: 'exact' })
  if (now === 'include') return withFilter(filters, { ...one, operator: 'is_not' })
  return without(filters, { ...one, operator: 'is_not' })
}
