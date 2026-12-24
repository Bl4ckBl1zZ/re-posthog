import { describeFilter, type PropertyFilter } from '@/components/property-filter'
import { done, type Fields, isFields, isText, Reader, type Settings } from '@/lib/stored-settings'

import type { Playlist, RecordingSearch } from './api'
import { countFilters, type EventFilter, type Filters, type Level, LEVELS, readFilters, SOURCES } from './filters'

const TINY = 0.001
/** Types of filters on properties that the list of recordings takes. */
const PROPERTIES = ['event', 'person', 'session', 'cohort', 'group', 'element', 'hogql', 'feature', 'event_metadata', 'person_metadata']

interface Group {
  leaves: Fields[]
  isChoice: boolean
}

/** PostHog's groups, as one list. A choice (`or`) inside of others has no place in one search, and is left out as a whole. */
function flat(group: unknown, reader: Reader): Group {
  if (!isFields(group)) return { leaves: [], isChoice: false }
  if (!Array.isArray(group.values)) return { leaves: [group], isChoice: false }
  const parts = (group.values as unknown[]).map((item) => flat(item, reader)).filter(({ leaves }) => leaves.length > 0)
  // The usual form is a group in a group.
  if (parts.length === 1 && parts[0]) return parts[0]
  const isChoice = group.type === 'OR'
  const hasBoth = parts.some((part) => part.isChoice !== isChoice && part.leaves.length > 1)
  if (!hasBoth) return { leaves: parts.flatMap(({ leaves }) => leaves), isChoice }
  if (isChoice) {
    noteChoice(parts.flatMap(({ leaves }) => leaves), reader)
    return { leaves: [], isChoice: false }
  }
  return {
    leaves: parts.flatMap((part) => {
      if (!part.isChoice) return part.leaves
      noteChoice(part.leaves, reader)
      return []
    }),
    isChoice: false,
  }
}

const noteChoice = (leaves: Fields[], reader: Reader) => reader.note(`filter_group (${leaves.map(nameOf).join(' or ')})`)

function nameOf(leaf: Fields): string {
  const { type, key, id, name } = leaf
  if (type === 'events' || type === 'actions') {
    const own = Array.isArray(leaf.properties) && leaf.properties.length > 0 ? ' with its own filters' : ''
    return `${leaf.negation === true ? 'not ' : ''}${type === 'events' ? 'event' : 'action'} ${[name, id].find(isText) ?? String(id)}${own}`
  }
  if (type === 'recording' || type === 'log_entry') return `${type === 'recording' ? 'recording' : 'console'} ${String(key)}`
  return isText(key) ? describeFilter(leaf as unknown as PropertyFilter) : 'unknown'
}

interface Part {
  property?: PropertyFilter
  /** Of an event that only has to be there. */
  name?: string
  event?: EventFilter
  search?: Partial<Filters>
}

/** One leaf in the form of our list, or null if the list cannot do it. */
function partOf(leaf: Fields): Part | null {
  const { type, key, operator, value, id, name } = leaf
  if (leaf.negation === true) return null
  // Those from long ago have no type, and are about the event.
  const own = (Array.isArray(leaf.properties) ? (leaf.properties as unknown[]) : []).filter(isFields).map((item) => ({ type: 'event', ...item })) as unknown as PropertyFilter[]
  const values = [value].flat()
  const text = values.length === 1 && isText(values[0]) ? values[0] : undefined
  if (type === 'events') {
    if (isText(id)) return own.length === 0 ? { name: id } : { event: { event: id, properties: own } }
    // "All events".
    return own.length === 0 ? null : { event: { properties: own } }
  }
  if (type === 'actions') {
    const action = Number(id)
    if (!Number.isSafeInteger(action) || action <= 0) return null
    return { event: { action, ...(isText(name) && { name }), ...(own.length > 0 && { properties: own }) } }
  }
  if (type === 'recording' && isText(operator)) {
    if (key === 'visited_page') return { property: { type: 'event', key: '$current_url', operator, value } as PropertyFilter }
    if (key === 'comment_text') {
      if (operator === 'is_set') return { search: { commented: true } }
      return operator === 'icontains' && text !== undefined ? { search: { comment: text } } : null
    }
    const source = SOURCES.find((item) => item === text)
    if (key === 'snapshot_source' && operator === 'exact' && source) return { search: { source } }
    const count = Number(values[0])
    if (['gt', 'gte'].includes(operator) && Number.isFinite(count) && count >= 0) {
      const least = operator === 'gt' ? count + 1 : count
      if (key === 'click_count') return { search: { clicks: least } }
      if (key === 'keypress_count') return { search: { keys: least } }
      if (key === 'mouse_activity_count') return { search: { mouse: least } }
    }
    return null
  }
  if (type === 'log_entry') {
    if (key === 'message' && operator === 'icontains' && text !== undefined) return { search: { console: text } }
    const levels = LEVELS.filter((level): level is Level => values.includes(level))
    if (key === 'level' && operator === 'exact' && levels.length > 0) return { search: { levels } }
    return null
  }
  if (isText(type) && PROPERTIES.includes(type) && isText(key)) return { property: leaf as unknown as PropertyFilter }
  return null
}

/** Playlists from long ago have lists instead of groups. As PostHog reads them. */
function modern(filters: Fields): Fields {
  const { events, actions, properties, console_logs: levels, console_search_query: text, session_recording_duration: length, duration_type_filter: kind, snapshot_source: source, ...rest } = filters
  if (filters.filter_group !== undefined || [events, actions, properties, levels, text, length, source].every((part) => part === undefined)) return filters
  const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
  const typed = (type: string, value: unknown) => list(value).map((item) => (isFields(item) ? { type, ...item } : item))
  return {
    ...rest,
    ...(isFields(length) && { duration: [{ ...length, key: isText(kind) ? kind : (length.key ?? 'active_seconds') }] }),
    filter_group: {
      type: filters.operand === 'OR' ? 'OR' : 'AND',
      values: [
        ...typed('events', events),
        ...typed('actions', actions),
        ...typed('event', properties),
        ...(list(levels).length > 0 ? [{ type: 'log_entry', key: 'level', operator: 'exact', value: levels }] : []),
        ...(isText(text) ? [{ type: 'log_entry', key: 'message', operator: 'icontains', value: text }] : []),
        ...(isFields(source) ? [source] : []),
      ],
    },
    operand: undefined,
  }
}

/** The filters of a playlist: ours are in `search`, the others are those of PostHog's list of recordings. */
export function readSavedFilter(filters: Fields): Settings<Pick<RecordingSearch, 'filters' | 'properties'> & { withoutTests: boolean }> {
  if (isFields(filters.search)) return { value: { filters: readFilters(filters.search), properties: [], withoutTests: false }, unknown: [] }
  const reader = new Reader(modern(filters))
  const found: Filters = { from: reader.text('date_from') ?? '-3d', to: reader.text('date_to') }
  const properties: PropertyFilter[] = []
  // Widgets have their own, and the list can be sorted by a click.
  for (const key of ['order', 'order_direction', 'limit', 'offset']) reader.take(key)
  found.person = reader.text('person_uuid')
  const lengths = reader.as('duration', (value) => (Array.isArray(value) ? value : undefined)) ?? []
  for (const length of lengths as unknown[]) {
    const { key, operator, value } = isFields(length) ? length : {}
    const isActive = key === 'active_seconds'
    const isLess = operator === 'lt' || operator === 'lte'
    const isKnown = (isActive || key === 'duration') && typeof value === 'number' && (isLess || operator === 'gt' || operator === 'gte')
    // Both kinds at once have no place in one search.
    if (!isKnown || (found.active !== undefined && found.active !== isActive)) {
      reader.note(`duration (${String(key)})`)
      continue
    }
    found.active = isActive
    if (isLess) found.max = operator === 'lt' ? value - TINY : value
    else found.min = operator === 'gt' ? value + TINY : value
  }
  const withoutTests = reader.flag('filter_test_accounts') ?? false
  const { leaves, isChoice } = flat(reader.take('filter_group'), reader)
  const parts = leaves.map((leaf) => partOf(leaf))
  if (isChoice && parts.some((part) => part === null)) {
    // Without one of the choices, others would be missing in the list.
    noteChoice(leaves, reader)
  } else {
    if (isChoice && leaves.length > 1) found.match = 'any'
    for (const [index, part] of parts.entries()) {
      const isTaken = part?.search && Object.keys(part.search).some((key) => found[key as keyof Filters] !== undefined)
      if (!part || isTaken) reader.note(`filter_group (${nameOf(leaves[index] ?? {})})`)
      else {
        if (part.property) properties.push(part.property)
        if (part.name !== undefined) found.events = [...(found.events ?? []), part.name]
        if (part.event) found.event_filters = [...(found.event_filters ?? []), part.event]
        Object.assign(found, part.search)
      }
    }
  }
  return done(reader, { filters: found, properties, withoutTests })
}

export interface SavedFilter {
  /** For the list of recordings. */
  search: Filters
  /** What the list cannot do, in words. */
  missing: string[]
}

/** Null for a playlist that only holds recordings. */
export function savedFilterOf({ filters, recording_count: count }: Pick<Playlist, 'filters' | 'recording_count'>): SavedFilter | null {
  if (Object.keys(filters).length === 0) return null
  const { value, unknown } = readSavedFilter(filters)
  const search: Filters = {
    ...value.filters,
    // Ours can lack it, and then the usual length counts. Those of PostHog say what they mean.
    ...(!filters.search && value.filters?.min === undefined && value.filters?.max === undefined && { min: 0 }),
    ...(value.properties && value.properties.length > 0 && { properties: [...value.properties] }),
    // Always said, or the usual of the project would count.
    withoutTests: value.withoutTests || value.filters?.withoutTests === true,
  }
  // Collections of PostHog can carry the usual filters, which say nothing.
  if (count > 0 && !filters.search && countFilters({ ...search, min: undefined, max: undefined }) === 0 && unknown.length === 0) return null
  const missing = unknown.map((name) => /^filter_group \((.*)\)$/s.exec(name)?.[1] ?? /^duration \((.*)\)$/.exec(name)?.[1] ?? name)
  return { search, missing: [...new Set(missing)] }
}
