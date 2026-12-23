import { describeFilter, type PropertyFilter } from '@/components/property-filter'
import { done, type Fields, isFields, isText, Reader, type Settings } from '@/lib/stored-settings'

import type { Playlist, RecordingSearch } from './api'
import { countFilters, type Filters, readFilters } from './filters'

const TINY = 0.001
/** Types of filters on properties that the list of recordings takes. */
const PROPERTIES = ['event', 'person', 'session', 'cohort', 'group', 'element', 'hogql', 'feature', 'event_metadata', 'person_metadata']

/** Leaves of PostHog's groups. The list needs all that is asked of it, so a choice (`or`) is left out as a whole. */
function leavesOf(group: unknown, reader: Reader): Fields[] {
  if (!isFields(group)) return []
  if (!Array.isArray(group.values)) return [group]
  const leaves = (group.values as unknown[]).flatMap((item) => leavesOf(item, reader))
  if (group.type !== 'OR' || leaves.length < 2) return leaves
  reader.note(`filter_group (${leaves.map(nameOf).join(' or ')})`)
  return []
}

function nameOf(leaf: Fields): string {
  const { type, key, id, name } = leaf
  if (type === 'events' || type === 'actions') return `${type === 'events' ? 'event' : 'action'} ${[name, id].find(isText) ?? String(id)}`
  if (type === 'recording' || type === 'log_entry') return `${type === 'recording' ? 'recording' : 'console'} ${String(key)}`
  return isText(key) ? describeFilter(leaf as unknown as PropertyFilter) : 'unknown'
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
  for (const leaf of leavesOf(reader.take('filter_group'), reader)) {
    const { type, key, operator, value, id } = leaf
    const isWhole = !(Array.isArray(leaf.properties) && leaf.properties.length > 0) && leaf.negation !== true
    const texts = [value].flat()
    const text = texts.length === 1 && isText(texts[0]) ? texts[0] : undefined
    if (isText(type) && PROPERTIES.includes(type) && isText(key)) properties.push(leaf as unknown as PropertyFilter)
    else if (type === 'events' && isText(id) && isWhole) found.events = [...(found.events ?? []), id]
    else if (type === 'actions' && isWhole && Number.isSafeInteger(Number(id)) && Number(id) > 0) {
      properties.push({ type: 'hogql', key: `matchesAction(${Number(id)})` })
    } else if (type === 'recording' && key === 'visited_page' && isText(operator)) {
      properties.push({ type: 'event', key: '$current_url', operator, value } as PropertyFilter)
    } else if (type === 'log_entry' && key === 'message' && operator === 'icontains' && found.console === undefined && text !== undefined) {
      found.console = text
    } else if (type === 'log_entry' && key === 'level' && operator === 'exact' && text === 'error') found.errors = true
    else reader.note(`filter_group (${nameOf(leaf)}${isWhole ? '' : ' with its own filters'})`)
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
    ...(value.properties && value.properties.length > 0 && { properties: [...value.properties] }),
    // Always said, or the usual of the project would count.
    withoutTests: value.withoutTests || value.filters?.withoutTests === true,
  }
  // Collections of PostHog can carry the usual filters, which say nothing.
  if (count > 0 && !filters.search && countFilters({ ...search, min: undefined, max: undefined }) === 0 && unknown.length === 0) return null
  const missing = unknown.map((name) => /^filter_group \((.*)\)$/s.exec(name)?.[1] ?? /^duration \((.*)\)$/.exec(name)?.[1] ?? name)
  return { search, missing: [...new Set(missing)] }
}
