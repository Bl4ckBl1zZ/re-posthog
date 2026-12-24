import type { PropertyFilter } from '@/components/property-filter'

import { type ActionStep, AUTOCAPTURE, type Matching } from './api'

export const PAGEVIEW = '$pageview'
export const SCREEN = '$screen'
export type StepType = typeof PAGEVIEW | typeof AUTOCAPTURE | typeof SCREEN | 'event'

export const typeOf = ({ event }: ActionStep): StepType => (event === PAGEVIEW || event === AUTOCAPTURE || event === SCREEN ? event : 'event')

/** Without what the other kind does not use, so that nothing counts that is not to be seen. */
export function withType(step: ActionStep, type: StepType): ActionStep {
  const { properties, url, url_matching } = step
  const others = properties?.filter((filter) => !isScreenName(filter))
  const kept: ActionStep = others === undefined ? {} : { properties: others }
  if (type === SCREEN) return { ...kept, event: SCREEN }
  if (type === 'event') return { ...kept, event: null }
  return { ...kept, event: type, ...(url && { url, url_matching: url_matching ?? 'contains' }) }
}

const SCREEN_NAME = '$screen_name'
const isScreenName = (filter: PropertyFilter) => filter.type === 'event' && filter.key === SCREEN_NAME
export type ScreenMatching = 'exact' | 'icontains' | 'regex'

/** The name of a screen is a filter like any other. It only has a field of its own. */
export function screenOf({ properties = [] }: ActionStep): { names: string[]; matching: ScreenMatching } {
  const found = properties.find(isScreenName) as { value?: unknown; operator?: string } | undefined
  const { value, operator } = found ?? {}
  const names = value === undefined || value === null || value === '' ? [] : [value].flat().map(String)
  return { names, matching: operator === 'exact' || operator === 'regex' ? operator : 'icontains' }
}

export function withScreen(step: ActionStep, names: readonly string[], matching: ScreenMatching): ActionStep {
  const others = filtersOf(step)
  const given = names.filter((name) => name !== '')
  if (given.length === 0) return { ...step, properties: others }
  const value = matching === 'exact' ? given : (given[0] ?? '')
  return { ...step, properties: [...others, { type: 'event', key: SCREEN_NAME, operator: matching, value } as PropertyFilter] }
}

/** All filters that have no field of their own. */
export const filtersOf = ({ event, properties = [] }: ActionStep): PropertyFilter[] =>
  event === SCREEN ? properties.filter((filter) => !isScreenName(filter)) : properties

export const withFilters = (step: ActionStep, filters: PropertyFilter[]): ActionStep => ({
  ...step,
  properties: step.event === SCREEN ? [...(step.properties ?? []).filter(isScreenName), ...filters] : filters,
})

/** An empty text would only match events without one. An empty box means that it does not matter. */
export function withField(step: ActionStep, field: 'text' | 'href' | 'url' | 'selector' | 'tag_name', value: string): ActionStep {
  const { [field]: _before, ...rest } = step
  return value === '' ? rest : { ...rest, [field]: value }
}

export const matchingOf = (step: ActionStep, field: 'text' | 'href' | 'url'): Matching => step[`${field}_matching`] ?? (field === 'url' ? 'contains' : 'exact')

/** Libraries send flags, groups and persons along, but a cohort needs the database. */
export const hasCohorts = (steps: readonly ActionStep[]) => steps.some(({ properties = [] }) => properties.some(({ type }) => type === 'cohort'))
