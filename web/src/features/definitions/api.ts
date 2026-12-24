import { type QueryClient, queryOptions, useInfiniteQuery } from '@tanstack/react-query'

import { usePages } from '@/api/pages'
import { type Page, projectPath, request } from '@/api/request'
import { environmentQuery, updateEnvironment } from '@/features/settings/api'

export type PropertyType = 'String' | 'Numeric' | 'Boolean' | 'DateTime' | 'Duration'
export type PropertyOwner = 'event' | 'person' | 'group' | 'session'

export interface Definition {
  id: string
  name: string
  description: string
  tags: string[]
  /** Someone checked that this is right. */
  verified: boolean
  /** Left out of the pickers. */
  hidden: boolean
}

export interface EventDefinition extends Definition {
  created_at: string | null
  last_seen_at: string | null
  /** Who to ask about it. */
  owner?: Author | null
  /** The property whose value says most about one of these events. */
  primary_property?: string | null
  /** Queries that named it in the last 30 days. */
  query_usage_30_day?: number
}

export interface PropertyDefinition extends Definition {
  property_type: PropertyType | null
}

export type DefinitionChange = Partial<Pick<Definition, 'description' | 'tags' | 'verified' | 'hidden'>> & {
  property_type?: PropertyType | null
  /** The id of a member, only for events. */
  owner?: number | null
  primary_property?: string | null
}

export type Kind = 'event_definitions' | 'property_definitions'

/** Whoever made something, as the server tells it. */
export interface Author {
  id: number
  uuid: string
  first_name: string
  email: string
}
export const authorName = (author: Author | null): string => (author === null ? '' : author.first_name || author.email)

/** Something that uses an event or an action. */
export interface Reference {
  type: 'insight' | 'experiment' | 'action' | 'cohort' | 'destination' | 'survey'
  id: string
  name: string
  short_id: string | null
  /** Null if all environments of the project have it. */
  team_id: number | null
  created_by: Author | null
  created_at: string
}

/** For the server: `-name` is by name, from the end. */
export type Ordering = 'name' | '-name' | 'last_seen_at' | '-last_seen_at'

export interface EventListFilters {
  search: string
  type: string | null
  verified: boolean | null
  tags: readonly string[]
  ordering: Ordering | null
}

const PAGE = 50

export const definitionsKey = (teamId: number, kind: Kind) => ['definitions', teamId, kind] as const
const path = (teamId: number, kind: Kind, rest = '') => projectPath(teamId, `${kind}/${rest}`)
const listed = (tags: readonly string[]) => (tags.length > 0 ? JSON.stringify(tags) : null)

export const useEventDefinitions = (teamId: number, { search, type, verified, tags, ordering }: EventListFilters) =>
  usePages<EventDefinition>(
    [...definitionsKey(teamId, 'event_definitions'), 'list', search, type, verified, tags, ordering],
    path(teamId, 'event_definitions'),
    { search, event_type: type, verified, tags: listed(tags), ordering, limit: PAGE },
  )

export interface PropertyListFilters {
  search: string
  owner: PropertyOwner
  groupTypeIndex: number | null
  verified: boolean | null
  tags: readonly string[]
  ordering: 'name' | '-name' | null
}

export const usePropertyList = (teamId: number, { search, owner, groupTypeIndex, verified, tags, ordering }: PropertyListFilters) =>
  usePages<PropertyDefinition>(
    [...definitionsKey(teamId, 'property_definitions'), 'list', search, owner, groupTypeIndex, verified, tags, ordering],
    path(teamId, 'property_definitions'),
    { search, type: owner, group_type_index: groupTypeIndex, verified, tags: listed(tags), ordering, limit: PAGE },
  )

export const definitionQuery = <K extends Kind>(teamId: number, kind: K, id: string) =>
  queryOptions({
    queryKey: [...definitionsKey(teamId, kind), 'one', id],
    queryFn: ({ signal }) =>
      request<K extends 'event_definitions' ? EventDefinition : PropertyDefinition>('GET', path(teamId, kind, `${encodeURIComponent(id)}/`), { signal }),
  })

/** Null if there is no such event yet. */
export const eventByNameQuery = (teamId: number, name: string) =>
  queryOptions({
    queryKey: [...definitionsKey(teamId, 'event_definitions'), 'named', name],
    queryFn: async ({ signal }) => {
      const query = { search: name, limit: 20 }
      const page = await request<Page<EventDefinition>>('GET', path(teamId, 'event_definitions'), { query, signal })
      return page.results.find((event) => event.name === name) ?? null
    },
  })

export const createEvent = (teamId: number, body: { name: string; description: string; tags: string[] }) =>
  request<EventDefinition>('POST', path(teamId, 'event_definitions'), { body })

export const changeDefinition = (teamId: number, kind: Kind, id: string, change: DefinitionChange) =>
  request('PATCH', path(teamId, kind, `${encodeURIComponent(id)}/`), { body: change })

export const deleteDefinition = (teamId: number, kind: Kind, id: string) =>
  request('DELETE', path(teamId, kind, `${encodeURIComponent(id)}/`))

export type TagsAction = 'add' | 'remove' | 'set'
export type BulkChange = { tags_action: TagsAction; tags: string[] } | { verified: boolean } | { hidden: boolean }

/** The server takes no more in one request. */
const AT_ONCE = 500

/** Answers how many there were. */
export async function changeDefinitions(teamId: number, kind: Kind, ids: readonly string[], change: BulkChange): Promise<number> {
  let updated = 0
  for (let start = 0; start < ids.length; start += AT_ONCE) {
    const body = { ids: ids.slice(start, start + AT_ONCE), ...change }
    updated += (await request<{ updated: number }>('POST', path(teamId, kind, 'bulk_update/'), { body })).updated
  }
  return updated
}

/** The tags that some event, or some property, has. */
export const definitionTagsQuery = (teamId: number, kind: Kind) =>
  queryOptions({
    queryKey: [...definitionsKey(teamId, kind), 'tags'],
    queryFn: async ({ signal }) => (await request<{ results: string[] }>('GET', path(teamId, kind, 'tags/'), { signal })).results,
  })

export const eventReferencesQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...definitionsKey(teamId, 'event_definitions'), 'references', id],
    queryFn: async ({ signal }) =>
      (await request<{ results: Reference[] }>('GET', path(teamId, 'event_definitions', `${encodeURIComponent(id)}/references/`), { signal })).results,
  })

/** The own properties of an event. Those of the libraries are the same everywhere. */
export function useEventProperties(teamId: number, event: string) {
  const list = useInfiniteQuery({
    queryKey: [...definitionsKey(teamId, 'property_definitions'), 'of-event', event],
    queryFn: ({ pageParam, signal }) =>
      request<Page<PropertyDefinition>>('GET', path(teamId, 'property_definitions'), {
        query: {
          type: 'event',
          event_names: JSON.stringify([event]),
          filter_by_event_names: true,
          exclude_core_properties: true,
          limit: PAGE,
          offset: pageParam,
        },
        signal,
      }),
    initialPageParam: 0,
    getNextPageParam: ({ next }, pages) => (next === null ? null : pages.length * PAGE),
  })
  return {
    rows: list.data?.pages.flatMap(({ results }) => results),
    error: list.isFetchNextPageError ? null : list.error,
    refetch: () => void list.refetch(),
    more: {
      hasMore: list.hasNextPage,
      isLoading: list.isFetchingNextPage,
      error: list.isFetchNextPageError ? list.error : null,
      load: () => void list.fetchNextPage(),
    },
  }
}

/**
 * The properties of the newest event of this name, as examples. One event of the last week, so that this
 * costs next to nothing, however many there are.
 */
export const exampleQuery = (teamId: number, event: string) =>
  queryOptions({
    queryKey: ['event-example', teamId, event],
    queryFn: async ({ signal }) => {
      const query = { event, limit: 1, after: '-7d' }
      const { results } = await request<{ results: { properties: Record<string, unknown> }[] }>('GET', projectPath(teamId, 'events/'), { query, signal })
      return results[0]?.properties ?? {}
    },
    staleTime: 60_000,
  })

/** The rules of a project for what is not stored, in PostHog's format. */
type EventFilter =
  | { type: 'condition'; field: 'event_name' | 'distinct_id'; operator: 'exact' | 'contains'; value: string }
  | { type: 'and' | 'or'; children: EventFilter[] }
  | { type: 'not'; child: EventFilter }

/** With one more event that is not stored. */
export function withDropped(filter: EventFilter | null, event: string): EventFilter {
  const rule: EventFilter = { type: 'condition', field: 'event_name', operator: 'exact', value: event }
  if (filter === null) return { type: 'or', children: [rule] }
  // Each of these drops events by itself. What has other rules stays as it is, next to the new one.
  const rules = filter.type === 'or' ? filter.children : [filter]
  const isThere = rules.some((one) => one.type === 'condition' && one.field === 'event_name' && one.operator === 'exact' && one.value === event)
  return { type: 'or', children: isThere ? rules : [...rules, rule] }
}

/** New events of this name are dropped from now on. The page “Event ingestion filtering” takes it back. */
export async function stopStoring(client: QueryClient, teamId: number, event: string) {
  // Read again: somebody may have changed the rules since this page was opened.
  const { settings } = await client.fetchQuery({ ...environmentQuery(teamId), staleTime: 0 })
  const event_filter = withDropped((settings.event_filter ?? null) as EventFilter | null, event)
  client.setQueryData(environmentQuery(teamId).queryKey, await updateEnvironment(teamId, { settings: { event_filter } }))
}
