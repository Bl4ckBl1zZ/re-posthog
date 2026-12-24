import type { QueryAnswer, QueryNode, QuerySpec } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { saveTable, type TableData } from '@/charts'

export interface MatchedRecording {
  session_id: string
  events: { uuid: string; timestamp: string; window_id?: string | null }[]
}

/** A person, a group or a session, as `actor` of an `ActorsQuery`. */
export interface Actor {
  id: string
  distinct_ids?: string[]
  /** Missing for a person who was deleted or merged since. */
  properties?: Record<string, unknown>
  group_type_index?: number
  group_key?: string
  session_id?: string
  /** Who had the session. */
  person?: { id?: string; properties?: Record<string, unknown>; distinct_ids?: string[] } | null
}

export type ActorRow = [actor: Actor, count: number | string | null, recordings: MatchedRecording[] | null, ...unknown[]]

export const kindOfActor = (actor: Actor | undefined): 'person' | 'group' | 'session' =>
  actor?.group_type_index !== undefined ? 'group' : actor?.session_id !== undefined ? 'session' : 'person'

const textOf = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

/** What it is called, for texts without a link. */
export const actorTitle = ({ id, distinct_ids, properties, group_key }: Actor): string =>
  textOf(properties?.email) ?? textOf(properties?.name) ?? group_key ?? distinct_ids?.[0] ?? id

export const isActor = (value: unknown): value is Actor => typeof value === 'object' && value !== null && 'id' in value && typeof value.id === 'string'

/** The most that the server gives at once. */
const MOST = 10_000
const text = (value: unknown): string | number | null =>
  value === null || value === undefined ? null : typeof value === 'number' || typeof value === 'string' ? value : JSON.stringify(value)

/** A row for each, with a column for each property that one of them has. */
export function actorsTable(actors: readonly Actor[]): TableData {
  const names = [...new Set(actors.flatMap(({ properties }) => Object.keys(properties ?? {})))].sort((a, b) => Number(a.startsWith('$')) - Number(b.startsWith('$')) || a.localeCompare(b))
  const cellOf = (value: unknown) => ({ raw: text(value), text: String(text(value) ?? '') })
  return {
    columns: ['id', 'distinct_id', ...names.map((name) => `properties.${name}`)],
    rows: actors.map(({ id, distinct_ids, properties = {} }) => [cellOf(id), cellOf(distinct_ids?.[0]), ...names.map((name) => cellOf(properties[name]))]),
  }
}

/**
 * Makes the file in the browser. For groups, sessions and searches, which the export of persons on the server does not
 * know. Answers how many are in it.
 */
export async function saveActors(teamId: number, { filtersOverride, variablesOverride }: Omit<QuerySpec, 'query'>, query: QueryNode, title: string): Promise<number> {
  const answer = await request<QueryAnswer<[Actor][]>>('POST', environmentPath(teamId, 'query/'), {
    body: { query: { ...query, select: ['actor'], limit: MOST }, filters_override: filtersOverride, variables_override: variablesOverride },
  })
  saveTable('csv', title, actorsTable(answer.results.map(([actor]) => actor)))
  return answer.results.length
}
