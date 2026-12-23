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

export interface Recording {
  id: string
  start_time: string
  /** Seconds. */
  recording_duration: number
  active_seconds: number
  start_url: string | null
  click_count: number
  console_error_count: number
}

export interface FlagReason {
  value: boolean | string
  evaluation: { reason: string; condition_index: number | null; description: string | null }
}

const PEOPLE = 'persons'
const GROUPS = 'groups'
export const peopleKey = (teamId: number) => [PEOPLE, teamId] as const
export const groupsKey = (teamId: number) => [GROUPS, teamId] as const

export function usePersons(teamId: number, search: string, filters: readonly PropertyFilter[]) {
  const pages = usePages<Person>([...peopleKey(teamId), 'list', search, filters], projectPath(teamId, 'persons/'), {
    search,
    properties: filters.length > 0 ? JSON.stringify(filters) : null,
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

export const splitPerson = (teamId: number, id: string, distinctIds: string[]) =>
  request('POST', personPath(teamId, id, 'split/'), { body: { distinct_ids_to_split: distinctIds } })

/** Puts the persons `ids` into the person `id`. */
export const mergePersons = (teamId: number, id: string, ids: string[]) =>
  request<Person>('POST', personPath(teamId, id, 'merge/'), { body: { ids } })

export const deletePerson = (teamId: number, id: string, withEvents: boolean) =>
  request('DELETE', personPath(teamId, id), { query: { delete_events: withEvents || null } })

/** Persons in one request of the server. */
const AT_ONCE = 1000

/** Deletes persons, and answers how many there were. */
export async function deletePersons(teamId: number, ids: readonly string[], withEvents: boolean): Promise<number> {
  let deleted = 0
  for (let start = 0; start < ids.length; start += AT_ONCE) {
    const body = { ids: ids.slice(start, start + AT_ONCE), delete_events: withEvents }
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
}

/** The address of a CSV file with all persons, or only with some of them. */
export function personsExportUrl(teamId: number, { search, filters = [], source, overrides }: ExportOptions = {}): string {
  const query = new URLSearchParams()
  if (search) query.set('search', search)
  if (filters.length > 0) query.set('properties', JSON.stringify(filters))
  if (source !== undefined) query.set('source', JSON.stringify(source))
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

export const personRecordingsQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'recordings', id],
    queryFn: ({ signal }) =>
      request<{ results: Recording[]; next: string | null }>('GET', projectPath(teamId, 'session_recordings'), {
        query: { person_id: id, date_from: 'all', limit: 100 },
        signal,
      }),
  })

export const personFlagsQuery = (teamId: number, distinctId: string) =>
  queryOptions({
    queryKey: [...peopleKey(teamId), 'flags', distinctId],
    queryFn: ({ signal }) =>
      request<Record<string, FlagReason>>('GET', projectPath(teamId, 'feature_flags/evaluation_reasons/'), {
        query: { distinct_id: distinctId },
        signal,
      }),
  })

export const useGroups = (teamId: number, index: number, search: string) =>
  usePages<Group>([...groupsKey(teamId), 'list', index, search], projectPath(teamId, 'groups/'), {
    group_type_index: index,
    search,
  })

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
