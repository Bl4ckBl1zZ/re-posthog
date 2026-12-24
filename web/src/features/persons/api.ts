import { queryOptions } from '@tanstack/react-query'

import { usePages } from '@/api/pages'
import { type Page, projectPath, request } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'

export type Properties = Record<string, unknown>

export interface Person {
  id: number
  uuid: string
  name: string
  /** Up to 10 in a list, and up to 2,500 for one person. */
  distinct_ids: string[]
  properties: Properties
  is_identified: boolean
  created_at: string
}

export interface Group {
  group_type_index: number
  group_key: string
  group_properties: Properties
  created_at: string
}

export interface PersonCohort {
  id: number
  name: string
  is_static: boolean
}

/** From the events of the last 90 days. */
export interface PersonGroup {
  group_type_index: number
  group_key: string
  name: string
  last_seen: string
}

export interface FlagReason {
  value: boolean | string
  evaluation: { reason: string; condition_index: number | null; description: string | null }
}

const PEOPLE = 'persons'
const GROUPS = 'groups'
export const peopleKey = (teamId: number) => [PEOPLE, teamId] as const
export const groupsKey = (teamId: number) => [GROUPS, teamId] as const

/** `order` is HogQL with a direction, such as `properties.plan ASC`. Who was first seen last comes first without it. */
export function usePersons(teamId: number, search: string, filters: readonly PropertyFilter[], order: string | null = null) {
  const pages = usePages<Person>([...peopleKey(teamId), 'list', search, filters, order], projectPath(teamId, 'persons/'), {
    search,
    properties: filters.length > 0 ? JSON.stringify(filters) : null,
    order_by: order,
  })
  // Who gets an earlier time between two pages is in both.
  const rows = pages.rows && [...new Map(pages.rows.map((person) => [person.uuid, person])).values()]
  return { ...pages, rows }
}

const personPath = (teamId: number, id: string, rest = '') =>
  projectPath(teamId, `persons/${encodeURIComponent(id)}/${rest}`)

export const personQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'one', id],
    queryFn: ({ signal }) => request<Person>('GET', personPath(teamId, id), { signal }),
  })

/** For addresses and searches that name a person by one of its ids. */
export const personOfIdQuery = (teamId: number, distinctId: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'of-id', distinctId],
    queryFn: async ({ signal }) => {
      const query = { distinct_id: distinctId, limit: 1 }
      const page = await request<Page<Person>>('GET', projectPath(teamId, 'persons/'), { query, signal })
      return page.results[0] ?? null
    },
  })

export const personChoicesQuery = (teamId: number, search: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'choices', search],
    queryFn: ({ signal }) =>
      request<Page<Person>>('GET', projectPath(teamId, 'persons/'), { query: { search, limit: 20 }, signal }),
  })

export const setPersonProperty = (teamId: number, id: string, key: string, value: unknown) =>
  request<Person>('POST', personPath(teamId, id, 'update_property/'), { body: { key, value } })

export const unsetPersonProperty = (teamId: number, id: string, key: string) =>
  request<Person>('POST', personPath(teamId, id, 'delete_property/'), { body: { $unset: key } })

/** Every ID becomes a person of its own, but the main one, or only those that are named. */
export type Split = { main_distinct_id?: string } | { distinct_ids_to_split: string[] }
export const splitPerson = (teamId: number, id: string, split: Split) => request('POST', personPath(teamId, id, 'split/'), { body: split })

/** Puts the persons `ids` into the person `id`. */
export const mergePersons = (teamId: number, id: string, ids: string[]) =>
  request<Person>('POST', personPath(teamId, id, 'merge/'), { body: { ids } })

/** What goes with a person. */
export interface Also {
  events: boolean
  recordings: boolean
}

export const deletePerson = (teamId: number, id: string, also: Also) =>
  request('DELETE', personPath(teamId, id), { query: { delete_events: also.events || null, delete_recordings: also.recordings || null } })

/** Persons in one request of the server. */
const AT_ONCE = 1000

/** Deletes persons, and answers how many there were. */
export async function deletePersons(teamId: number, ids: readonly string[], also: Also): Promise<number> {
  let deleted = 0
  for (let start = 0; start < ids.length; start += AT_ONCE) {
    const body = { ids: ids.slice(start, start + AT_ONCE), delete_events: also.events, delete_recordings: also.recordings }
    const answer = await request<{ persons_deleted: number }>('POST', projectPath(teamId, 'persons/bulk_delete/'), { body })
    deleted += answer.persons_deleted
  }
  return deleted
}

interface ExportOptions {
  search?: string
  filters?: readonly PropertyFilter[]
  /** The persons behind a number of an insight. Not with the others. */
  source?: unknown
  /** Filters of a dashboard, for `source`. */
  overrides?: Record<string, unknown> | undefined
  /** `id`, `name`, `distinct_id`, `other_distinct_ids`, `is_identified`, `first_seen`, `properties.<name>`, `other_properties`. */
  columns?: readonly string[] | undefined
}

/** What people mostly need of a list of persons. */
export const IMPORTANT_COLUMNS = ['id', 'name', 'distinct_id', 'first_seen', 'properties.email', 'properties.name'] as const

/** More would not fit into a page of the browser. The file of the server has all. */
export const EXPORT_PERSONS = 10_000

/** The persons of a list, page by page, as many as an export of the browser takes. */
export async function fetchPersons(teamId: number, search: string, filters: readonly PropertyFilter[], order: string | null, signal: AbortSignal) {
  const query = { search, properties: filters.length > 0 ? JSON.stringify(filters) : null, order_by: order, limit: 1000 }
  const rows = new Map<string, Person>()
  let page = await request<Page<Person>>('GET', projectPath(teamId, 'persons/'), { query, signal })
  for (;;) {
    for (const person of page.results) rows.set(person.uuid, person)
    if (page.next === null || rows.size >= EXPORT_PERSONS) break
    const { pathname, search: rest } = new URL(page.next, window.location.origin)
    page = await request<Page<Person>>('GET', pathname + rest, { signal })
  }
  return { persons: [...rows.values()], hasMore: page.next !== null }
}

/** The address of a CSV file with all persons, or only with some of them. */
export function personsExportUrl(teamId: number, { search, filters = [], source, overrides, columns }: ExportOptions = {}): string {
  const query = new URLSearchParams()
  if (search) query.set('search', search)
  if (filters.length > 0) query.set('properties', JSON.stringify(filters))
  if (source !== undefined) query.set('source', JSON.stringify(source))
  if (columns) query.set('columns', JSON.stringify(columns))
  if (overrides) query.set('filters_override', JSON.stringify(overrides))
  const text = query.toString()
  return `${projectPath(teamId, 'persons/export/')}${text && `?${text}`}`
}

export const personGroupsQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'groups', id],
    queryFn: ({ signal }) => request<{ results: PersonGroup[] }>('GET', personPath(teamId, id, 'groups/'), { signal }),
  })

export const personCohortsQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'cohorts', id],
    queryFn: ({ signal }) =>
      request<{ results: PersonCohort[] }>('GET', personPath(teamId, id, 'cohorts/'), { signal }),
  })

/** `groups` are keys by the type of group. */
export const reasonsQuery = (teamId: number, distinctId: string, groups?: Record<string, string>) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'flags', distinctId, groups],
    queryFn: ({ signal }) =>
      request<Record<string, FlagReason>>('GET', projectPath(teamId, 'feature_flags/evaluation_reasons/'), {
        query: { distinct_id: distinctId, groups: groups ? JSON.stringify(groups) : null },
        signal,
      }),
  })

export const useGroups = (teamId: number, index: number, search: string, filters: readonly PropertyFilter[] = [], order: string | null = null) =>
  usePages<Group>([...groupsKey(teamId), 'list', index, search, filters, order], projectPath(teamId, 'groups/'), {
    group_type_index: index,
    search,
    properties: filters.length > 0 ? JSON.stringify(filters) : null,
    order_by: order,
  })

export async function fetchGroups(teamId: number, index: number, search: string, filters: readonly PropertyFilter[], order: string | null, signal: AbortSignal) {
  const query = { group_type_index: index, search, properties: filters.length > 0 ? JSON.stringify(filters) : null, order_by: order, limit: 1000 }
  const groups: Group[] = []
  let page = await request<Page<Group>>('GET', projectPath(teamId, 'groups/'), { query, signal })
  for (;;) {
    groups.push(...page.results)
    if (page.next === null || groups.length >= EXPORT_PERSONS) break
    const { pathname, search: rest } = new URL(page.next, window.location.origin)
    page = await request<Page<Group>>('GET', pathname + rest, { signal })
  }
  return { groups, hasMore: page.next !== null }
}

const which = (index: number, key: string) => ({ group_type_index: index, group_key: key })

export const groupQuery = (teamId: number, index: number, key: string) =>
  queryOptions({
    queryKey: [...groupsKey(teamId), 'one', index, key],
    queryFn: ({ signal }) =>
      request<Group>('GET', projectPath(teamId, 'groups/find/'), { query: which(index, key), signal }),
  })

export const setGroupProperty = (teamId: number, index: number, key: string, name: string, value: unknown) =>
  request<Group>('POST', projectPath(teamId, 'groups/update_property/'), {
    query: which(index, key),
    body: { key: name, value },
  })

export const unsetGroupProperty = (teamId: number, index: number, key: string, name: string) =>
  request<Group>('POST', projectPath(teamId, 'groups/delete_property/'), {
    query: which(index, key),
    body: { $unset: name },
  })

export const renameGroupType = (teamId: number, index: number, singular: string | null, plural: string | null) =>
  request('PATCH', projectPath(teamId, 'groups_types/update_metadata/'), {
    body: [{ group_type_index: index, name_singular: singular, name_plural: plural }],
  })
