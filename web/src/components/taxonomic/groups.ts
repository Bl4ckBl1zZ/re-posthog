import type { GroupType } from '../property-filter/api'
import type { CohortFilter, FilterType, PropertyFilter } from '../property-filter/filter'
import type { PropertyKind, PropertyOperator } from '../property-filter/operators'

/**
 * Where something to pick comes from. `feature_flags` are the values that flags had in an event, `flags` the
 * flags themselves, for a flag that depends on another one.
 */
export type TaxonomicGroup =
  | 'events'
  | 'actions'
  | 'event_properties'
  | 'person_properties'
  | 'group_properties'
  | 'session_properties'
  | 'cohorts'
  | 'elements'
  | 'feature_flags'
  | 'event_metadata'
  | 'page_urls'
  | 'screens'
  | 'autocapture_texts'
  | 'recordings'
  | 'logs'
  | 'sql'
  | 'email_addresses'
  | 'flags'

export interface TaxonomicItem {
  group: TaxonomicGroup
  /** The name as it is stored, not the readable one: `$pageview`. See `eventLabel` and `propertyLabel` for showing it. */
  name: string
  /**
   * What goes into a query: the id of an action, cohort or flag, `$feature/<key>` for the value of a flag, the address of a
   * page, the expression of SQL, and else the same as `name`.
   */
  value: string | number
  /** Which kind of group, for `group_properties`. */
  groupTypeIndex?: number
  /** Of a property, if it is known. */
  propertyType?: PropertyKind | null
}

/** Limits what can be picked: a question for each entry, or a list of the values that are fine. */
export type Accept = ((item: TaxonomicItem) => boolean) | readonly (string | number)[]
export const toTest = (accept: Accept | undefined): ((item: TaxonomicItem) => boolean) =>
  accept === undefined ? () => true : typeof accept === 'function' ? accept : ({ value }) => accept.includes(value)

/** One line of a picker. */
export interface Entry {
  /** Unique in all groups. */
  id: string
  item: TaxonomicItem
  /** The readable name. */
  label: string
  /** What the card says about it. */
  about?: About
}

export interface About {
  definitionId?: string
  description?: string
  tags?: string[]
  verified?: boolean
  createdAt?: string | null
  lastSeenAt?: string | null
}

/** A group with a title of its own. Each kind of group in the project is one, with its own properties. */
export interface Category {
  id: string
  group: TaxonomicGroup
  title: string
  groupTypeIndex?: number
}

const TITLES: Record<TaxonomicGroup, string> = {
  events: 'Events',
  actions: 'Actions',
  event_properties: 'Event properties',
  person_properties: 'Person properties',
  group_properties: 'Group properties',
  session_properties: 'Session properties',
  cohorts: 'Cohorts',
  elements: 'Autocapture elements',
  feature_flags: 'Feature flags',
  event_metadata: 'Event metadata',
  page_urls: 'Pageview URLs',
  screens: 'Screens',
  autocapture_texts: 'Autocapture texts',
  recordings: 'Replay',
  logs: 'Console logs',
  sql: 'SQL expression',
  email_addresses: 'Email addresses',
  flags: 'Feature flags',
}

/** For the box to search in: "Search events and actions". */
const NOUNS: Partial<Record<TaxonomicGroup, string>> = {
  events: 'events',
  actions: 'actions',
  event_properties: 'properties',
  person_properties: 'properties',
  group_properties: 'properties',
  session_properties: 'properties',
  cohorts: 'cohorts',
  page_urls: 'pages',
  screens: 'screens',
  feature_flags: 'flags',
  flags: 'flags',
  email_addresses: 'email addresses',
}

export function searchLabel(groups: readonly TaxonomicGroup[]): string {
  const nouns = [...new Set(groups.flatMap((group) => NOUNS[group] ?? []))].slice(0, 3)
  const last = nouns.pop()
  if (last === undefined) return 'Search'
  return `Search ${nouns.length > 0 ? `${nouns.join(', ')} and ` : ''}${last}`
}

export function categoriesOf(groups: readonly TaxonomicGroup[], groupTypes: readonly GroupType[]): Category[] {
  return groups.flatMap((group): Category[] => {
    if (group !== 'group_properties') return [{ id: group, group, title: TITLES[group] }]
    return groupTypes.map(({ group_type_index: index, name_singular, group_type }) => {
      const title = `${name_singular ?? group_type} properties`
      return { id: `group ${index}`, group, title: title.charAt(0).toUpperCase() + title.slice(1), groupTypeIndex: index }
    })
  })
}

export const entryId = ({ group, groupTypeIndex, value }: TaxonomicItem) => `${group} ${groupTypeIndex ?? ''} ${value}`

const GROUP_OF_TYPE: Record<FilterType, TaxonomicGroup> = {
  event: 'event_properties',
  person: 'person_properties',
  session: 'session_properties',
  group: 'group_properties',
  cohort: 'cohorts',
  flag: 'flags',
  feature: 'feature_flags',
  element: 'elements',
  event_metadata: 'event_metadata',
  recording: 'recordings',
  log_entry: 'logs',
  hogql: 'sql',
}
/** The groups of the picker that make filters of these types. */
export const groupsOf = (types: readonly FilterType[]): TaxonomicGroup[] => types.map((type) => GROUP_OF_TYPE[type])

/** Finished filters on the address of a page, a screen or an email address stand behind the properties, as in PostHog. */
export function withShortcutGroups(groups: readonly TaxonomicGroup[]): TaxonomicGroup[] {
  const position = Math.max(...(['event_properties', 'person_properties', 'feature_flags', 'event_metadata'] as const).map((group) => groups.indexOf(group))) + 1
  return [...groups.slice(0, position), 'page_urls', 'screens', 'email_addresses', ...groups.slice(position)]
}

/** The item that a filter was made of. `null` if no picker has such a thing. */
export function itemOf(filter: PropertyFilter): TaxonomicItem | null {
  if (filter.type === 'person_metadata') return null
  const group = GROUP_OF_TYPE[filter.type]
  if (filter.type === 'cohort') {
    return filter.value === null ? null : { group, name: filter.cohort_name ?? `Cohort ${filter.value}`, value: filter.value }
  }
  if (filter.type === 'flag') return { group, name: filter.label ?? `Flag ${filter.key}`, value: Number(filter.key) }
  if (filter.type === 'feature') return { group, name: filter.key.replace(/^\$feature\//, ''), value: filter.key }
  return { group, name: filter.key, value: filter.key, ...(filter.type === 'group' && { groupTypeIndex: filter.group_type_index }) }
}

const DEFAULT_OPERATOR: Record<PropertyKind, PropertyOperator> = {
  String: 'exact',
  Numeric: 'exact',
  Boolean: 'exact',
  DateTime: 'is_date_after',
  Duration: 'gt',
}

/**
 * The condition that begins with what was picked. Some are finished at once, such as a cohort or the address of a page. `null`
 * for events and actions, which are no conditions on properties.
 */
export function filterOf({ group, name, value, groupTypeIndex, propertyType }: TaxonomicItem): PropertyFilter | null {
  const operator = propertyType ? DEFAULT_OPERATOR[propertyType] : 'exact'
  const key = String(value)
  switch (group) {
    case 'events':
    case 'actions':
      return null
    case 'event_properties':
      return { type: 'event', key, operator }
    case 'person_properties':
      return { type: 'person', key, operator }
    case 'session_properties':
      return { type: 'session', key, operator }
    case 'group_properties':
      return { type: 'group', key, operator, group_type_index: groupTypeIndex ?? 0 }
    case 'cohorts':
      return { type: 'cohort', key: 'id', value: Number(value), operator: 'in', cohort_name: name } satisfies CohortFilter
    case 'flags':
      return { type: 'flag', key, label: name, operator: 'flag_evaluates_to', value: true }
    case 'feature_flags':
      return { type: 'feature', key, operator: 'exact' }
    case 'elements':
      return { type: 'element', key, operator: 'exact' }
    case 'event_metadata':
      return { type: 'event_metadata', key, operator: key === 'timestamp' ? 'is_date_after' : 'exact' }
    case 'recordings':
      return { type: 'recording', key, operator: key.endsWith('_count') ? 'gt' : key === 'visited_page' || key === 'comment_text' ? 'icontains' : 'exact' }
    case 'logs':
      return { type: 'log_entry', key, operator: key === 'message' ? 'icontains' : 'exact' }
    case 'page_urls':
      return { type: 'event', key: '$current_url', operator: 'exact', value: [key] }
    case 'screens':
      return { type: 'event', key: '$screen_name', operator: 'exact', value: [key] }
    case 'autocapture_texts':
      return { type: 'event', key: '$el_text', operator: 'exact', value: [key] }
    case 'email_addresses':
      return { type: 'person', key: 'email', operator: 'exact', value: [key] }
    case 'sql':
      return { type: 'hogql', key }
  }
}
