import type { FilterValue, PropertyFilter } from '@/components/property-filter/filter'

type Simple = PropertyFilter & { type: 'event' | 'session'; value?: FilterValue }

/** What a click on a row stands for: conditions on one property each. */
export interface Drill {
  /** Conditions around it, such as the country of a region. They are added if missing, and stay. */
  around?: PropertyFilter[]
  filters: PropertyFilter[]
}

/** Operators that a click can add a value to. */
const JOINS = ['exact', 'is_cleaned_path_exact']

const isSameProperty = (a: PropertyFilter, b: PropertyFilter) => a.type === b.type && a.key === b.key
const valuesOf = (filter: PropertyFilter): unknown[] => {
  const { value } = filter as Simple
  return Array.isArray(value) ? value : value === undefined || value === null ? [] : [value]
}

/** The condition with the same property and operator that a click changes. */
const partner = (current: readonly PropertyFilter[], next: PropertyFilter) =>
  current.findIndex(
    (one) =>
      isSameProperty(one, next) &&
      one.operator === next.operator &&
      // Others, such as a pattern, only fit as a whole.
      (next.operator === 'is_not_set' || JOINS.includes(String(next.operator)) || String(valuesOf(one)) === String(valuesOf(next))),
  )

/** Whether exactly this is what the page is filtered by already. */
export const isOn = (current: readonly PropertyFilter[], next: PropertyFilter): boolean => {
  const found = current[partner(current, next)]
  if (!found) return false
  const [value] = valuesOf(next)
  return next.operator === 'is_not_set' || valuesOf(found).some((one) => String(one) === String(value))
}

/** A second value is added to the first. The same value again takes the condition away, or leaves only it if there are several. */
function toggleOne(current: readonly PropertyFilter[], next: PropertyFilter): PropertyFilter[] {
  const at = partner(current, next)
  if (at < 0) {
    // "Not set" and a value cannot both be true.
    const rest = current.filter((one) => !isSameProperty(one, next) || (one.operator !== 'is_not_set' && next.operator !== 'is_not_set'))
    return [...rest, next]
  }
  if (next.operator === 'is_not_set') return current.toSpliced(at, 1)
  const before = valuesOf(current[at]!)
  const [value] = valuesOf(next)
  if (!before.some((one) => String(one) === String(value))) {
    return current.with(at, { ...current[at]!, value: [...before, value] } as PropertyFilter)
  }
  return before.length > 1 ? current.with(at, next) : current.toSpliced(at, 1)
}

export function toggleFilters(current: readonly PropertyFilter[], { around = [], filters }: Drill): PropertyFilter[] {
  let next = [...current]
  // What is around goes in together with the first value inside of it.
  const isAdded = filters.some((filter) => !isOn(next, filter))
  if (isAdded) for (const filter of around) if (!isOn(next, filter)) next = toggleOne(next, filter)
  for (const filter of filters) next = toggleOne(next, filter)
  return next
}
