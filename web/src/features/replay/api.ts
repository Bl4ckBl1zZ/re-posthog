import { queryOptions } from '@tanstack/react-query'

import type { QueryAnswer } from '@/api/query'
import type { PropertyFilter } from '@/components/property-filter'
import { ApiError, environmentPath, projectPath, request, send } from '@/api/request'

import { type Filters, resolveDate } from './filters'

export interface Recording {
  id: string
  distinct_id: string
  person_id: string | null
  start_time: string
  end_time: string
  /** Seconds. */
  recording_duration: number
  active_seconds: number
  inactive_seconds: number
  start_url: string | null
  click_count: number
  keypress_count: number
  mouse_activity_count: number
  console_log_count: number
  console_warn_count: number
  console_error_count: number
  event_count: number
  block_count: number
  /** Compressed, in bytes. */
  size: number
  snapshot_source: string
  ongoing: boolean
  /** Unless it is in a playlist. */
  expires_at: string
}

export interface RecordingPage {
  results: Recording[]
  next: string | null
}

const path = (teamId: number, rest = '') => projectPath(teamId, `session_recordings${rest}`)
const recordingPath = (teamId: number, id: string, rest = '') => path(teamId, `/${encodeURIComponent(id)}${rest}`)

/** A search with what the page of recordings does not offer, for widgets of dashboards. */
export interface RecordingSearch {
  filters: Filters
  limit?: number
  /** On the events of the session. */
  properties?: readonly PropertyFilter[]
  withoutTests?: boolean
  /** Short id of the playlist to choose from. */
  playlist?: string
}

export function listRecordings(teamId: number, search: Filters | RecordingSearch, timezone: string, after: string | null, signal: AbortSignal) {
  const { filters, limit, properties = [], withoutTests, playlist }: RecordingSearch = 'filters' in search ? search : { filters: search }
  const { from, to, events, active, min, max, errors, ...rest } = filters
  const length = active ? 'active_seconds' : 'duration'
  return request<RecordingPage>('GET', path(teamId), {
    query: {
      date_from: resolveDate(from ?? '-3d', timezone) ?? 'all',
      date_to: to ? resolveDate(to, timezone, true) : null,
      [`${length}_min`]: min,
      [`${length}_max`]: max,
      console_errors_min: errors ? 1 : null,
      events: events ? JSON.stringify(events) : null,
      distinct_id: rest.distinct_id,
      person_id: rest.person,
      url: rest.url,
      console_text: rest.console,
      order: rest.order,
      direction: rest.direction,
      after,
      limit,
      properties: properties.length > 0 ? JSON.stringify(properties) : null,
      filter_test_accounts: withoutTests || null,
      playlist,
    },
    signal,
  })
}

export const recordingQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['recording', teamId, id],
    queryFn: ({ signal }) => request<Recording>('GET', recordingPath(teamId, id), { signal }),
  })

export const deleteRecordings = (teamId: number, ids: string[]) =>
  request<{ deleted_count: number }>('POST', path(teamId, '/bulk_delete'), { body: { session_recording_ids: ids } })

// --- Data of one recording ---------------------------------------------------------------

export interface Block {
  id: string
  window_id: string
  first_timestamp: string
  last_timestamp: string
  event_count: number
  size: number
  is_missing: boolean
}

export const blocksQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['recording-blocks', teamId, id],
    queryFn: async ({ signal }) => {
      const blocks: Block[] = []
      let after: string | null = null
      do {
        const page: { results: Block[]; next: string | null } = await request('GET', recordingPath(teamId, id, '/blocks'), {
          query: { after },
          signal,
        })
        blocks.push(...page.results)
        after = page.next
      } while (after !== null)
      return blocks
    },
    // The player plans with this list. A new one would start it again.
    staleTime: Infinity,
    gcTime: 0,
  })

/** One line for each event. Milliseconds; without a limit, from the first or to the last. */
export async function getSnapshots(
  teamId: number,
  id: string,
  range: { start: number | null; end: number | null },
  signal: AbortSignal,
): Promise<string> {
  const response = await send('GET', recordingPath(teamId, id, '/snapshots'), { query: range, signal })
  return response.text()
}

// --- What the session is linked with -------------------------------------------------------

export interface SessionEvent {
  uuid: string
  event: string
  /** Milliseconds. */
  time: number
  url: string
  /** What was pressed, or the message of an error. */
  text: string
}

const hogql = async <Row>(teamId: number, query: string, values: Record<string, unknown>, signal: AbortSignal) => {
  const answer = await request<QueryAnswer<Row[]>>('POST', environmentPath(teamId, 'query/'), {
    body: { query: { kind: 'HogQLQuery', query, values } },
    signal,
  })
  return answer.results
}

const DAY = 86_400_000
/** Enough for any real session, and what the list can still show. */
export const MAX_EVENTS = 5000

export const sessionEventsQuery = (teamId: number, recording: Pick<Recording, 'id' | 'start_time' | 'end_time'>) =>
  queryOptions({
    queryKey: ['session-events', teamId, recording.id],
    queryFn: async ({ signal }) => {
      type Row = [uuid: string, event: string, time: number | string, url: string | null, text: string | null]
      const rows = await hogql<Row>(
        teamId,
        `SELECT toString(uuid), event, toUnixTimestamp64Milli(timestamp),
           coalesce(properties.$current_url, properties.$screen_name, ''),
           coalesce(properties.$el_text, properties.$exception_message, '')
         FROM events
         WHERE $session_id = {session} AND timestamp >= toDateTime({from}) AND timestamp <= toDateTime({to})
         ORDER BY timestamp LIMIT ${MAX_EVENTS}`,
        {
          session: recording.id,
          from: new Date(Date.parse(recording.start_time) - DAY).toISOString(),
          to: new Date(Date.parse(recording.end_time) + DAY).toISOString(),
        },
        signal,
      )
      return rows.map(
        ([uuid, event, time, url, text]): SessionEvent => ({ uuid, event, time: Number(time), url: url ?? '', text: text ?? '' }),
      )
    },
    retry: false,
    refetchOnWindowFocus: false,
  })

export const eventPropertiesQuery = (teamId: number, sessionId: string, event: Pick<SessionEvent, 'uuid' | 'time'>) =>
  queryOptions({
    queryKey: ['event-properties', teamId, event.uuid],
    queryFn: async ({ signal }) => {
      const [row] = await hogql<[unknown]>(
        teamId,
        `SELECT properties FROM events WHERE $session_id = {session} AND toString(uuid) = {uuid}
         AND timestamp >= toDateTime({from}) AND timestamp <= toDateTime({to}) LIMIT 1`,
        {
          session: sessionId,
          uuid: event.uuid,
          from: new Date(event.time - DAY).toISOString(),
          to: new Date(event.time + DAY).toISOString(),
        },
        signal,
      )
      const value = row?.[0]
      return (typeof value === 'string' ? JSON.parse(value) : (value ?? {})) as Record<string, unknown>
    },
    retry: false,
    staleTime: Infinity,
  })

export interface PersonDetails {
  uuid: string
  name: string
  distinct_ids: string[]
  is_identified: boolean
  properties: Record<string, unknown>
  created_at: string
}

/** Null if nobody is known by this id, as with events without person profiles. */
export const personQuery = (teamId: number, uuid: string) =>
  queryOptions({
    queryKey: ['person', teamId, uuid],
    queryFn: ({ signal }) =>
      request<PersonDetails>('GET', projectPath(teamId, `persons/${uuid}`), { signal }).catch((error: unknown) => {
        if (error instanceof ApiError && error.status === 404) return null
        throw error
      }),
  })

// --- Playlists -----------------------------------------------------------------------------

export interface Playlist {
  short_id: string
  name: string
  description: string
  /** Ours are in `search`. Others come from PostHog and are kept as they are. */
  filters: { search?: Filters } & Record<string, unknown>
  recording_count: number
  created_by: number | null
  created_at: string
}

export const playlistsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['playlists', teamId],
    queryFn: ({ signal }) =>
      request<{ results: Playlist[] }>('GET', path(teamId, '/playlists'), { signal }).then((page) => page.results),
  })

export const playlistQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['playlists', teamId, id],
    queryFn: ({ signal }) => request<Playlist>('GET', path(teamId, `/playlists/${encodeURIComponent(id)}`), { signal }),
  })

export const playlistRecordingsQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['playlists', teamId, id, 'recordings'],
    queryFn: ({ signal }) =>
      request<{ results: Recording[] }>('GET', path(teamId, `/playlists/${encodeURIComponent(id)}/recordings`), {
        signal,
      }).then((page) => page.results),
  })

export type PlaylistInput = Partial<Pick<Playlist, 'name' | 'description' | 'filters'>>

export const createPlaylist = (teamId: number, body: PlaylistInput) =>
  request<Playlist>('POST', path(teamId, '/playlists'), { body })
export const updatePlaylist = (teamId: number, id: string, body: PlaylistInput) =>
  request<Playlist>('PATCH', path(teamId, `/playlists/${encodeURIComponent(id)}`), { body })
export const deletePlaylist = (teamId: number, id: string) =>
  request<undefined>('DELETE', path(teamId, `/playlists/${encodeURIComponent(id)}`))

const itemPath = (teamId: number, id: string, sessionId: string) =>
  path(teamId, `/playlists/${encodeURIComponent(id)}/recordings/${encodeURIComponent(sessionId)}`)
export const addToPlaylist = (teamId: number, id: string, sessionId: string) =>
  request<undefined>('PUT', itemPath(teamId, id, sessionId))
export const removeFromPlaylist = (teamId: number, id: string, sessionId: string) =>
  request<undefined>('DELETE', itemPath(teamId, id, sessionId))

// --- Settings ------------------------------------------------------------------------------

/** PostHog's names, which the SDKs get in their form through `/flags`. */
export interface RecordingOptions {
  capture_console_log_opt_in?: boolean | null
  capture_performance_opt_in?: boolean | null
  session_recording_sample_rate?: string | null
  session_recording_minimum_duration_milliseconds?: number | null
  session_recording_network_payload_capture_config?: { recordHeaders?: boolean; recordBody?: boolean } | null
  session_recording_masking_config?: { maskAllInputs?: boolean; maskTextSelector?: string } | null
  recording_domains?: string[] | null
}

export interface RecordingSettings {
  session_recording_opt_in: boolean
  replay_retention_days: number
  settings: RecordingOptions
}

export const recordingSettingsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['environment', teamId, 'recording'],
    queryFn: ({ signal }) => request<RecordingSettings>('GET', environmentPath(teamId), { signal }),
  })

/** Only what is sent changes, also inside of `settings`. */
export const updateRecordingSettings = (teamId: number, body: Partial<RecordingSettings>) =>
  request<RecordingSettings>('PATCH', environmentPath(teamId), { body })
