import { isComplete, type PropertyFilter } from '@/components/property-filter'
import type { FilterValue } from '@/components/property-filter/filter'
import type { PropertyOperator } from '@/components/property-filter/operators'

/** Criteria of a dynamic cohort, as PostHog stores them. */
export type Behaviour =
  | 'performed_event'
  | 'performed_event_multiple'
  | 'performed_event_first_time'
  | 'performed_event_sequence'
  | 'performed_event_regularly'
  | 'stopped_performing_event'
  | 'restarted_performing_event'

export type Unit = 'day' | 'week' | 'month' | 'year' | 'hour' | 'minute'
type Subject = 'events' | 'actions'

export interface BehaviourCriterion {
  type: 'behavioral'
  value: Behaviour
  /** Name of the event or id of the action. */
  key: string | number
  event_type: Subject
  negation?: boolean
  event_filters?: PropertyFilter[]
  operator?: 'gte' | 'lte' | 'exact' | 'gt' | 'lt' | 'eq'
  operator_value?: number | string
  time_value?: number | string
  time_interval?: Unit
  /** Instead of `time_value`, in the format of date ranges. */
  explicit_datetime?: string | null
  explicit_datetime_to?: string | null
  seq_event?: string | number
  seq_event_type?: Subject
  seq_time_value?: number | string
  seq_time_interval?: Unit
  min_periods?: number | string
  total_periods?: number | string
}

export interface PersonCriterion {
  type: 'person'
  key: string
  operator: PropertyOperator
  value?: FilterValue
  negation?: boolean
}
export interface CohortCriterion {
  type: 'cohort'
  key: 'id'
  value: number | string | null
  negation?: boolean
  operator?: string
}

/** Columns of persons, such as `created_at`. Only shown. */
export interface MetadataCriterion {
  type: 'person_metadata'
  key: string
  operator?: string
  value?: unknown
  negation?: boolean
}

export type Criterion = BehaviourCriterion | PersonCriterion | CohortCriterion | MetadataCriterion
export interface Group {
  type: 'AND' | 'OR'
  values: Criterion[]
}
export interface Groups {
  type: 'AND' | 'OR'
  values: Group[]
}
export interface Filters {
  properties?: unknown
  /** Leaves out who the filters for internal and test users name. Only those about persons count. */
  filterTestAccounts?: boolean
}

export const BEHAVIOURS: Record<Behaviour, { is: string; not: string }> = {
  performed_event: { is: 'Completed event', not: 'Did not complete event' },
  performed_event_multiple: { is: 'Completed an event multiple times', not: 'Did not complete an event multiple times' },
  performed_event_first_time: { is: 'Completed an event for the first time', not: 'Did not complete an event for the first time' },
  performed_event_sequence: { is: 'Completed a sequence of events', not: 'Did not complete a sequence of events' },
  performed_event_regularly: { is: 'Completed an event regularly', not: 'Did not complete an event regularly' },
  stopped_performing_event: { is: 'Stopped doing an event', not: 'Did not stop doing an event' },
  restarted_performing_event: { is: 'Started doing an event again', not: 'Did not start doing an event again' },
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const isGroup = (value: unknown): value is { type: 'AND' | 'OR'; values: unknown[] } =>
  isObject(value) && Array.isArray(value.values) && (value.type === 'AND' || value.type === 'OR')

const ALIASES: Record<string, Behaviour> = { performed_event_multiple_times: 'performed_event_multiple' }

function toCriterion(value: unknown): Criterion | undefined {
  if (!isObject(value)) return undefined
  if (value.type === 'behavioral') {
    const kind = ALIASES[String(value.value)] ?? String(value.value)
    return kind in BEHAVIOURS ? ({ ...value, value: kind } as BehaviourCriterion) : undefined
  }
  const known = value.type === 'person' || value.type === 'cohort' || value.type === 'person_metadata'
  return known ? (value as unknown as Criterion) : undefined
}

/**
 * The criteria as groups of rows, which is what the editor can change. `undefined` for something
 * else, such as groups in groups in groups: these are made with the API and only shown.
 */
export function toGroups(filters: Filters | null | undefined): Groups | undefined {
  const root = filters?.properties
  if (root === undefined || root === null) return { type: 'OR', values: [] }
  if (!isGroup(root)) return undefined
  const read = (values: unknown[]) => {
    const found = values.map(toCriterion)
    return found.every((criterion) => criterion !== undefined) ? found : undefined
  }
  if (!root.values.some(isGroup)) {
    const values = read(root.values)
    return values && { type: 'OR', values: [{ type: root.type, values }] }
  }
  const groups: Group[] = []
  for (const group of root.values) {
    const values = isGroup(group) ? read(group.values) : read([group])
    if (!values) return undefined
    groups.push({ type: isGroup(group) ? group.type : 'AND', values })
  }
  return { type: root.type, values: groups }
}

export const newCriterion = (): BehaviourCriterion => ({
  type: 'behavioral',
  value: 'performed_event',
  key: '',
  event_type: 'events',
  explicit_datetime: '-30d',
})

const isPositive = (value: unknown) => {
  const number = Number(value)
  return value !== '' && value !== null && Number.isInteger(number) && number > 0
}

const SECONDS: Record<Unit, number> = {
  minute: 60,
  hour: 3600,
  day: 86_400,
  week: 604_800,
  month: 2_592_000,
  year: 31_536_000,
}
const seconds = (value: unknown, unit: Unit | undefined) => Number(value) * SECONDS[unit ?? 'day']

/** What is still missing, for people. `undefined` if it can be saved. */
export function problemOf(criterion: Criterion): string | undefined {
  if (criterion.type === 'cohort') return criterion.value === null ? 'Choose a cohort.' : undefined
  if (criterion.type === 'person') return isComplete(criterion) ? undefined : 'Choose a property and a value.'
  if (criterion.type === 'person_metadata') return undefined
  const { value: kind } = criterion
  if (criterion.key === '') return 'Choose an event or action.'
  if (criterion.event_filters?.some((filter) => !isComplete(filter))) return 'A filter has no value yet.'
  if (kind === 'performed_event_multiple' || kind === 'performed_event_regularly') {
    if (!isPositive(criterion.operator_value)) return 'Say how many times.'
  }
  const hasWindow = isPositive(criterion.time_value) && criterion.time_interval !== undefined
  const hasSecond = isPositive(criterion.seq_time_value) && criterion.seq_time_interval !== undefined
  if (kind === 'performed_event_regularly') {
    if (!hasWindow || !isPositive(criterion.min_periods) || !isPositive(criterion.total_periods)) {
      return 'Say how long and how many the periods are.'
    }
    if (Number(criterion.min_periods) > Number(criterion.total_periods)) return 'There are not that many periods.'
    return undefined
  }
  if (kind === 'stopped_performing_event' || kind === 'restarted_performing_event') {
    if (!hasWindow || !hasSecond) return 'Say how long the periods are.'
    const [whole, recent] = [
      seconds(criterion.time_value, criterion.time_interval),
      seconds(criterion.seq_time_value, criterion.seq_time_interval),
    ]
    return recent < whole ? undefined : 'The second period must be shorter than the first.'
  }
  if (kind === 'performed_event_sequence') {
    if (criterion.seq_event === undefined || criterion.seq_event === '') return 'Choose what comes after it.'
    if (!hasSecond) return 'Say how long after it.'
  }
  return criterion.explicit_datetime || hasWindow ? undefined : 'Choose a period.'
}

/** Whether all of it can be saved. */
export const isReady = (groups: Groups) =>
  groups.values.length > 0 &&
  groups.values.every(({ values }) => values.length > 0 && values.every((value) => problemOf(value) === undefined))

/** The same criterion with another behaviour. What both have stays. */
export function withBehaviour(before: Criterion, value: Behaviour): BehaviourCriterion {
  const old: BehaviourCriterion = before.type === 'behavioral' ? before : newCriterion()
  const next: BehaviourCriterion = {
    type: 'behavioral',
    value,
    key: old.key,
    event_type: old.event_type,
    ...(old.event_filters && { event_filters: old.event_filters }),
    ...(('negation' in before ? before.negation : false) && { negation: true }),
  }
  const day: Unit = 'day'
  switch (value) {
    case 'performed_event_regularly':
      return {
        ...next,
        operator: old.operator ?? 'gte',
        operator_value: old.operator_value ?? 1,
        time_value: 1,
        time_interval: 'week',
        min_periods: 3,
        total_periods: 4,
      }
    case 'stopped_performing_event':
    case 'restarted_performing_event':
      return { ...next, time_value: 30, time_interval: day, seq_time_value: 7, seq_time_interval: day }
    default:
      break
  }
  const from = old.explicit_datetime ?? rolling(old) ?? '-30d'
  Object.assign(next, { explicit_datetime: from })
  if (old.explicit_datetime_to) next.explicit_datetime_to = old.explicit_datetime_to
  if (value === 'performed_event_multiple') {
    next.operator = old.operator ?? 'gte'
    next.operator_value = old.operator_value ?? 2
  }
  if (value === 'performed_event_sequence') {
    Object.assign(next, { seq_event: '', seq_event_type: 'events', seq_time_value: 1, seq_time_interval: day })
  }
  return next
}

/** `time_value` and `time_interval` as the start of a date range. */
export function rolling({ time_value, time_interval }: BehaviourCriterion): string | undefined {
  if (!isPositive(time_value) || !time_interval) return undefined
  return `-${time_value}${time_interval === 'minute' ? 'M' : time_interval.charAt(0)}`
}
