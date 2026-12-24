import { keepPreviousData, useInfiniteQuery } from '@tanstack/react-query'
import { useMemo } from 'react'

import { type Page, projectPath, request, type RequestOptions } from '@/api/request'
import { eventLabel, fitsSearch, hiddenEventNames, hiddenPropertyNames, propertyLabel } from '@/lib/labels'
import { useStored } from '@/lib/stored'

import type { PropertyKind } from '../property-filter/operators'
import { type Category, type Entry, entryId, type TaxonomicGroup, type TaxonomicItem } from './groups'

const PAGE = 50
const MINUTE = 60_000

interface Definition {
  id: string
  name: string
  description?: string | null
  tags?: string[]
  verified?: boolean
  created_at?: string | null
  last_seen_at?: string | null
  property_type?: PropertyKind | null
}
interface Named {
  id: number
  name?: string | null
  key?: string
  description?: string | null
  tags?: string[]
  created_at?: string | null
}
interface Part {
  entries: Entry[]
  /** How many to leave out for the next part. `null` at the end. */
  next: number | null
}

/** Those that are the same in every project. */
const FIXED: Partial<Record<TaxonomicGroup, string[]>> = {
  elements: ['text', 'tag_name', 'href', 'selector'],
  event_metadata: ['event', 'distinct_id', 'person_id', 'timestamp'],
  recordings: ['snapshot_source', 'visited_page', 'comment_text', 'click_count', 'keypress_count', 'mouse_activity_count', 'console_error_count'],
  logs: ['level', 'message'],
}
/** Values of one property, which are picked instead of the property. */
const VALUES: Partial<Record<TaxonomicGroup, { path: string; key: string; events?: string[] }>> = {
  page_urls: { path: 'events/values/', key: '$current_url', events: ['$pageview'] },
  screens: { path: 'events/values/', key: '$screen_name', events: ['$screen'] },
  autocapture_texts: { path: 'events/values/', key: '$el_text', events: ['$autocapture'] },
  email_addresses: { path: 'persons/values/', key: 'email' },
}
/** These ask the events themselves, not a list of names, so a search over all groups needs more to go by. */
export const isSlow = (group: TaxonomicGroup) => group in VALUES
const PROPERTY_TYPES: Partial<Record<TaxonomicGroup, string>> = {
  event_properties: 'event',
  feature_flags: 'event',
  person_properties: 'person',
  session_properties: 'session',
  group_properties: 'group',
}

export const toEntry = (item: TaxonomicItem, label: string, about?: Entry['about']): Entry => ({ id: entryId(item), item, label, ...(about && { about }) })

const aboutDefinition = (definition: Definition): Entry['about'] => ({
  definitionId: definition.id,
  ...(definition.description && { description: definition.description }),
  tags: definition.tags ?? [],
  verified: definition.verified ?? false,
  createdAt: definition.created_at ?? null,
  lastSeenAt: definition.last_seen_at ?? null,
})

/** The readable name of something that was picked before. */
export function labelOf({ group, name, value }: TaxonomicItem): string {
  if (group === 'events') return eventLabel(name)
  if (group in PROPERTY_TYPES || group in FIXED) return propertyLabel(String(value), group === 'event_metadata' ? 'event_metadata' : group)
  return name
}

interface Asked {
  search: string
  eventNames: readonly string[]
  /** Leaves out properties that these events never had. */
  onlySeen: boolean
}

async function load(teamId: number, category: Category, { search, eventNames, onlySeen }: Asked, offset: number, signal: AbortSignal): Promise<Part> {
  const { group, groupTypeIndex } = category
  const get = <T>(path: string, query: RequestOptions['query']) => request<Page<T>>('GET', projectPath(teamId, path), { query: { limit: PAGE, offset: offset || null, ...query }, signal })
  const part = <T>(page: Page<T>, entries: Entry[]): Part => ({ entries, next: page.next === null || page.results.length === 0 ? null : offset + page.results.length })

  const fixed = FIXED[group]
  if (fixed) return { entries: fixed.map((name) => toEntry({ group, name, value: name }, propertyLabel(name, group))), next: null }

  const values = VALUES[group]
  if (values) {
    const { results } = await request<{ results: { name: unknown }[] }>('GET', projectPath(teamId, values.path), {
      query: { key: values.key, value: search, event_names: values.events ? JSON.stringify(values.events) : null },
      signal,
    })
    const texts = results.map(({ name }) => String(name)).filter((name) => name !== '')
    return { entries: texts.map((name) => toEntry({ group, name, value: name }, name)), next: null }
  }

  if (group === 'events') {
    const others = offset === 0 ? hiddenEventNames(search) : []
    const [page, ...found] = await Promise.all([
      get<Definition>('event_definitions/', { search, exclude_hidden: true }),
      // The server has not heard of the readable names.
      ...others.map((name) => get<Definition>('event_definitions/', { search: name, limit: 5, exclude_hidden: true })),
    ])
    const more = found.flatMap(({ results }) => results).filter(({ name }) => others.includes(name))
    const all = new Map([...more, ...page.results].map((definition) => [definition.name, definition]))
    return part(page, [...all.values()].map((definition) => toEntry({ group, name: definition.name, value: definition.name }, eventLabel(definition.name), aboutDefinition(definition))))
  }

  const type = PROPERTY_TYPES[group]
  if (type !== undefined) {
    const isOfEvent = type === 'event'
    const query = {
      type,
      group_type_index: groupTypeIndex ?? null,
      exclude_hidden: true,
      is_feature_flag: isOfEvent ? group === 'feature_flags' : null,
      ...(isOfEvent && eventNames.length > 0 && { event_names: JSON.stringify(eventNames), filter_by_event_names: onlySeen }),
    }
    const others = offset === 0 && (type === 'event' || type === 'person') && group !== 'feature_flags' ? hiddenPropertyNames(search) : []
    const [page, found] = await Promise.all([
      get<Definition>('property_definitions/', { ...query, search }),
      others.length > 0 ? get<Definition>('property_definitions/', { ...query, properties: JSON.stringify(others) }) : null,
    ])
    const all = new Map([...page.results, ...(found?.results ?? [])].map((definition) => [definition.name, definition]))
    return part(
      page,
      [...all.values()].map((definition) => {
        const { name, property_type: propertyType = null } = definition
        const item: TaxonomicItem = {
          group,
          name: group === 'feature_flags' ? name.replace(/^\$feature\//, '') : name,
          value: name,
          propertyType,
          ...(groupTypeIndex !== undefined && { groupTypeIndex }),
        }
        return toEntry(item, propertyLabel(name, group), aboutDefinition(definition))
      }),
    )
  }

  if (group === 'sql') return { entries: [], next: null }
  const path = group === 'actions' ? 'actions/' : group === 'cohorts' ? 'cohorts/' : 'feature_flags/'
  const page = await get<Named>(path, { search })
  return part(
    page,
    page.results.map(({ id, name, key, description, tags, created_at }) => {
      const label = (group === 'flags' ? key : name) || `${group === 'flags' ? 'Flag' : group === 'cohorts' ? 'Cohort' : 'Action'} ${id}`
      return toEntry({ group, name: label, value: id }, label, { ...(description && { description }), tags: tags ?? [], createdAt: created_at ?? null })
    }),
  )
}

/** One group of a picker, page by page. What does not fit `typed` is left out, so nothing old can be picked while the next is on its way. */
export function useEntries(teamId: number, category: Category, asked: Asked, typed: string, enabled: boolean) {
  const { search, eventNames, onlySeen } = asked
  // Only these depend on the events. The same list for all others saves asking again.
  const isOfEvent = category.group === 'event_properties' || category.group === 'feature_flags'
  const events = isOfEvent ? eventNames : []
  const isFixed = category.group in FIXED
  const query = useInfiniteQuery({
    queryKey: ['taxonomic', teamId, category.id, isFixed ? '' : search, events, isOfEvent && events.length > 0 && onlySeen],
    queryFn: ({ pageParam, signal }) => load(teamId, category, { search, eventNames: events, onlySeen }, pageParam, signal),
    initialPageParam: 0,
    getNextPageParam: ({ next }) => next,
    placeholderData: keepPreviousData,
    staleTime: MINUTE,
    enabled: enabled && category.group !== 'sql',
  })
  const entries = useMemo(() => {
    const all = query.data?.pages.flatMap((part) => part.entries) ?? []
    return [...new Map(all.filter(({ label, item }) => fitsSearch(typed, label, item.name, String(item.value))).map((entry) => [entry.id, entry])).values()]
  }, [query.data, typed])
  return {
    entries,
    isLoading: query.isLoading || (query.isPlaceholderData && query.isFetching),
    error: query.isFetchNextPageError ? null : query.error,
    more: {
      hasMore: query.hasNextPage,
      isLoading: query.isFetchingNextPage,
      error: query.isFetchNextPageError ? query.error : null,
      load: () => void query.fetchNextPage(),
    },
  }
}

const MOST_RECENT = 60

function readItems(value: unknown): TaxonomicItem[] | undefined {
  if (!Array.isArray(value)) return undefined
  return value.filter((item: unknown): item is TaxonomicItem => {
    if (typeof item !== 'object' || item === null) return false
    const { group, name, value: own } = item as Partial<Record<keyof TaxonomicItem, unknown>>
    return typeof group === 'string' && typeof name === 'string' && (typeof own === 'string' || typeof own === 'number')
  })
}
const NOTHING: TaxonomicItem[] = []

/** What was picked lately, and what someone has pinned. Kept for each project in this browser. */
export function useKept(teamId: number) {
  const [recent, setRecent] = useStored(`taxonomic-recent:${teamId}`, readItems, NOTHING)
  const [pinned, setPinned] = useStored(`taxonomic-pinned:${teamId}`, readItems, NOTHING)
  const without = (items: TaxonomicItem[], item: TaxonomicItem) => items.filter((other) => entryId(other) !== entryId(item))
  return {
    recent,
    pinned,
    isPinned: (item: TaxonomicItem) => pinned.some((other) => entryId(other) === entryId(item)),
    remember: (item: TaxonomicItem) => setRecent([item, ...without(recent, item)].slice(0, MOST_RECENT)),
    togglePin: (item: TaxonomicItem) => {
      const rest = without(pinned, item)
      setPinned(rest.length < pinned.length ? rest : [...pinned, item])
    },
  }
}
