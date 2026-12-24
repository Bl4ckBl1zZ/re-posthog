import type { PropertyFilter } from '@/components/property-filter'

type Properties = Record<string, unknown>
type Test = (properties: Properties) => boolean

const listOf = (value: unknown): string[] => (Array.isArray(value) ? value : value === undefined || value === null ? [] : [value]).map(String)
const textOf = (value: unknown) => (typeof value === 'object' && value !== null ? JSON.stringify(value) : String(value))

function pattern(value: string): RegExp | null {
  try {
    return new RegExp(value)
  } catch {
    return null
  }
}

/** Null for a condition that only the server can check. */
function testOf(filter: PropertyFilter, clean: (path: string) => string): Test | null {
  if (filter.type !== 'event') return null
  const { key, operator = 'exact', value } = filter as { key: string; operator?: string; value?: unknown }
  const wanted = listOf(value)
  const found = (properties: Properties) => {
    const given = properties[key]
    return given === undefined || given === null || given === '' ? null : textOf(given)
  }
  const when = (fits: (text: string) => boolean): Test => (properties) => {
    const text = found(properties)
    return text !== null && fits(text)
  }
  const not =
    (test: Test): Test =>
    (properties) =>
      !test(properties)
  const contains = when((text) => wanted.some((one) => text.toLowerCase().includes(one.toLowerCase())))
  const isExact = when((text) => wanted.includes(text))
  const isPath = when((text) => wanted.some((one) => clean(one) === clean(text)))
  const expression = pattern(wanted[0] ?? '')
  const isLike = when((text) => expression?.test(text) ?? false)
  switch (operator) {
    case 'exact':
      return isExact
    case 'is_not':
      return not(isExact)
    case 'icontains':
      return contains
    case 'not_icontains':
      return not(contains)
    case 'regex':
      return expression && isLike
    case 'not_regex':
      return expression && not(isLike)
    case 'is_cleaned_path_exact':
      return isPath
    case 'is_cleaned_path_not_exact':
      return not(isPath)
    case 'is_set':
      return when(() => true)
    case 'is_not_set':
      return not(when(() => true))
    default:
      return null
  }
}

/** Whether an event fits all conditions. Null if the browser cannot tell, for example for one on people. */
export function liveTest(filters: readonly PropertyFilter[], clean: (path: string) => string): Test | null {
  const tests = filters.map((filter) => testOf(filter, clean))
  if (tests.some((test) => test === null)) return null
  return (properties) => tests.every((test) => test?.(properties))
}
