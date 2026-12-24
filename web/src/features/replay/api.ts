import { queryOptions } from '@tanstack/react-query'

import type { QueryAnswer } from '@/api/query'
import type { PropertyFilter } from '@/components/property-filter'
import { ApiError, environmentPath, projectPath, request, send, sendRequest } from '@/api/request'

import { type Filters, resolveDate } from './filters'

export interface Recording {
  id: string
  distinct_id: string
  person_id: string | null
  /** The address or name, if the person has one. */
  person_name?: string | null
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
  /** 0 to 100. */
  activity_score?: number
  /** Whether I have watched it. */
  viewed?: boolean
  /** Names of the others who have. */
  viewers?: string[]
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
  hideViewed?: 'mine' | 'anybody' | null
}

export function listRecordings(teamId: number, search: Filters | RecordingSearch, timezone: string, after: string | null, signal: AbortSignal) {
  const { filters, limit, properties = [], withoutTests, playlist, hideViewed }: RecordingSearch = 'filters' in search ? search : { filters: search }
  const { from, to, events, active, min, max, errors, ...rest } = filters
  const eventFilters = filters.event_filters?.map(({ name: _, ...filter }) => filter)
  const conditions = [...(filters.properties ?? []), ...properties]
  const length = active ? 'active_seconds' : 'duration'
  return request<RecordingPage>('GET', path(teamId), {
    query: {
      date_from: resolveDate(from ?? '-3d', timezone) ?? 'all',
      date_to: to ? resolveDate(to, timezone, true) : null,
      [`${length}_min`]: min,
      [`${length}_max`]: max,
      console_errors_min: errors ? 1 : null,
      match: filters.match,
      events: events ? JSON.stringify(events) : null,
      event_filters: eventFilters ? JSON.stringify(eventFilters) : null,
      console_levels: rest.levels ? JSON.stringify(rest.levels) : null,
      click_count_min: rest.clicks,
      keypress_count_min: rest.keys,
      mouse_activity_count_min: rest.mouse,
      snapshot_source: rest.source,
      hide_viewed: hideViewed,
      distinct_id: rest.distinct_id,
      person_id: rest.person,
      url: rest.url,
      console_text: rest.console,
      commented: rest.commented || null,
      comment_text: rest.comment,
      order: rest.order,
      direction: rest.direction,
      after,
      limit,
      properties: conditions.length > 0 ? JSON.stringify(conditions) : null,
      filter_test_accounts: withoutTests || filters.withoutTests || null,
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

export const markViewed = (teamId: number, ids: string[], viewed: boolean) =>
  request<undefined>('POST', path(teamId, '/viewed'), { body: { session_recording_ids: ids, viewed } })

export const recordingsExist = (teamId: number, ids: string[]) =>
  request<{ results: Record<string, boolean> }>('POST', path(teamId, '/batch_check_exists'), { body: { session_ids: ids } }).then(
    ({ results }) => results,
  )

/** Sessions that are being recorded now. */
export const liveQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['recordings-live', teamId],
    queryFn: ({ signal }) => request<{ count: number }>('GET', path(teamId, '/live'), { signal }),
    refetchInterval: 30_000,
  })

/** Browser, system, place and more, by the names that events have for them. */
export type SessionProperties = Record<string, string | number | boolean>

export const propertiesQuery = (teamId: number, ids: string[]) =>
  queryOptions({
    queryKey: ['recording-properties', teamId, ids],
    queryFn: ({ signal }) =>
      request<{ results: Record<string, SessionProperties> }>('GET', path(teamId, '/properties'), {
        query: { session_ids: JSON.stringify(ids) },
        signal,
      }).then(({ results }) => results),
    enabled: ids.length > 0,
    staleTime: Infinity,
  })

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

type GetPage<Item> = (after: string | null) => Promise<{ results: Item[]; next: string | null }>

/** All pages, up to `most` items. */
async function allPages<Item>(get: GetPage<Item>, most = Infinity): Promise<Item[]> {
  const items: Item[] = []
  let after: string | null = null
  do {
    const page: Awaited<ReturnType<GetPage<Item>>> = await get(after)
    items.push(...page.results)
    after = page.next
  } while (after !== null && items.length < most)
  return items
}

/** The player plans with this list. A new one would start it again. */
const KEEP = { staleTime: Infinity, gcTime: 0 }

export const blocksQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['recording-blocks', teamId, id],
    queryFn: ({ signal }) =>
      allPages((after) =>
        request<{ results: Block[]; next: string | null }>('GET', recordingPath(teamId, id, '/blocks'), { query: { after }, signal }),
      ),
    ...KEEP,
  })

/** Milliseconds. Without a limit, from the first or to the last event. */
export interface Range {
  start: number | null
  end: number | null
}

/** One line for each event. */
export async function getSnapshots(teamId: number, id: string, range: Range, signal: AbortSignal): Promise<string> {
  const response = await send('GET', recordingPath(teamId, id, '/snapshots'), { query: { ...range }, signal })
  return response.text()
}

// --- Links for people without an account ---------------------------------------------------

export interface Sharing {
  enabled: boolean
  access_token: string | null
  created_at: string | null
  /** From PostHog. */
  password_required: boolean
  /** The link also shows the console and the requests. */
  show_inspector?: boolean
}

export const sharingQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['recording-sharing', teamId, id],
    queryFn: ({ signal }) => request<Sharing>('GET', recordingPath(teamId, id, '/sharing'), { signal }),
  })
export const shareRecording = (
  teamId: number,
  id: string,
  body: { enabled: boolean; password_required?: boolean; show_inspector?: boolean },
) => request<Sharing>('PATCH', recordingPath(teamId, id, '/sharing'), { body })
export const renewRecordingLink = (teamId: number, id: string) =>
  request<Sharing>('POST', recordingPath(teamId, id, '/sharing/refresh'))

export type SharedRecording = Pick<
  Recording,
  'start_time' | 'end_time' | 'recording_duration' | 'active_seconds' | 'snapshot_source'
>

/** Who is signed in here does not matter, so the server is not told. */
function sendShared(token: string, pass: string | null, rest: string, query: Record<string, string | number | null>, signal: AbortSignal) {
  const url = new URL(`/api/shared_recordings/${encodeURIComponent(token)}${rest}`, window.location.origin)
  for (const [name, value] of Object.entries(query)) if (value !== null) url.searchParams.set(name, String(value))
  const headers = pass === null ? {} : { Authorization: `Bearer ${pass}` }
  return sendRequest(new Request(url, { headers, signal, credentials: 'omit' }))
}

export const sharedRecordingQuery = (token: string, pass: string | null) =>
  queryOptions({
    queryKey: ['shared-recording', token, pass],
    queryFn: async ({ signal }) => (await (await sendShared(token, pass, '', {}, signal)).json()) as SharedRecording,
  })

export const sharedBlocksQuery = (token: string, pass: string | null) =>
  queryOptions({
    queryKey: ['shared-recording', token, pass, 'blocks'],
    queryFn: ({ signal }) =>
      allPages(
        async (after) =>
          (await (await sendShared(token, pass, '/blocks', { after }, signal)).json()) as { results: Block[]; next: string | null },
      ),
    ...KEEP,
  })

export async function getSharedSnapshots(token: string, pass: string | null, range: Range, signal: AbortSignal): Promise<string> {
  return (await sendShared(token, pass, '/snapshots', { ...range }, signal)).text()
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
  /** Of the property that says most about events of this name. Empty without one. */
  primary?: string
}

const hogql = async <Row>(teamId: number, query: string, values: Record<string, unknown>, signal: AbortSignal) => {
  const answer = await request<QueryAnswer<Row[]>>('POST', environmentPath(teamId, 'query/'), {
    body: { query: { kind: 'HogQLQuery', query, values } },
    signal,
  })
  return answer.results
}

const DAY = 86_400_000
/** What the lists still show without getting slow. */
export const MAX_ENTRIES = 20_000

export const sessionEventsQuery = (teamId: number, recording: Pick<Recording, 'id'>) =>
  queryOptions({
    queryKey: ['session-events', teamId, recording.id],
    queryFn: async ({ signal }) => {
      type Row = Omit<SessionEvent, 'time'> & { timestamp: string }
      const rows = await allPages(
        (after) =>
          request<{ results: Row[]; next: string | null }>('GET', recordingPath(teamId, recording.id, '/events'), {
            query: { after },
            signal,
          }),
        MAX_ENTRIES,
      )
      return rows.map(({ timestamp, ...row }): SessionEvent => ({ ...row, time: Date.parse(timestamp) }))
    },
    retry: false,
    refetchOnWindowFocus: false,
  })

export interface ConsoleMessage {
  /** Milliseconds. */
  time: number
  level: 'info' | 'warn' | 'error'
  message: string
}

/** Of the whole recording, also of what the player has not loaded yet. */
export const consoleQuery = (teamId: number, id: string, search: string) =>
  queryOptions({
    queryKey: ['recording-console', teamId, id, search],
    queryFn: async ({ signal }) => {
      type Row = Omit<ConsoleMessage, 'time'> & { timestamp: string }
      const rows = await allPages(
        (after) =>
          request<{ results: Row[]; next: string | null }>('GET', recordingPath(teamId, id, '/console'), {
            query: { search, after },
            signal,
          }),
        MAX_ENTRIES,
      )
      return rows.map(({ timestamp, ...row }): ConsoleMessage => ({ ...row, time: Date.parse(timestamp) }))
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
  /** How many of them I have watched. */
  watched_count?: number
  pinned?: boolean
  /** Whether the recording that was asked for is in it. */
  contains?: boolean | null
  created_by: number | null
  created_by_name?: string | null
  created_at: string
  updated_at?: string
}

export const playlistsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['playlists', teamId],
    queryFn: ({ signal }) =>
      request<{ results: Playlist[] }>('GET', path(teamId, '/playlists'), { signal }).then((page) => page.results),
  })

/** The same list, which also tells where one recording is. */
export const playlistsWithQuery = (teamId: number, sessionId: string) =>
  queryOptions({
    queryKey: ['playlists', teamId, 'with', sessionId],
    queryFn: ({ signal }) =>
      request<{ results: Playlist[] }>('GET', path(teamId, '/playlists'), { query: { session_id: sessionId }, signal }).then(
        (page) => page.results,
      ),
  })

export const BUILT_IN = ['history', 'commented', 'shared', 'expiring'] as const
export type BuiltIn = (typeof BUILT_IN)[number]

export interface BuiltInPlaylist {
  kind: BuiltIn
  recording_count: number
  watched_count: number
}

export const builtInQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['playlists', teamId, 'built-in'],
    queryFn: ({ signal }) =>
      request<{ results: BuiltInPlaylist[] }>('GET', path(teamId, '/built_in_playlists'), { signal }).then((page) => page.results),
  })

export const builtInRecordingsQuery = (teamId: number, kind: BuiltIn) =>
  queryOptions({
    queryKey: ['playlists', teamId, 'built-in', kind],
    queryFn: ({ signal }) =>
      request<{ results: Recording[] }>('GET', path(teamId, `/built_in_playlists/${kind}/recordings`), { signal }).then(
        (page) => page.results,
      ),
    // The history puts what plays now to the top, and the next one would be the one before.
    refetchOnWindowFocus: false,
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

export type PlaylistInput = Partial<Pick<Playlist, 'name' | 'description' | 'filters' | 'pinned'>> & {
  /** Short id of the one whose filters and recordings a new one gets. */
  copy_of?: string
  /** Brings a deleted one back. */
  deleted?: false
}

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

const changeMany = (what: string) => (teamId: number, id: string, sessionIds: string[]) =>
  request<{ changed_count: number }>('POST', path(teamId, `/playlists/${encodeURIComponent(id)}/recordings/${what}`), {
    body: { session_recording_ids: sessionIds },
  })
export const addManyToPlaylist = changeMany('bulk_add')
export const removeManyFromPlaylist = changeMany('bulk_remove')

// --- Settings ------------------------------------------------------------------------------

/** PostHog's names, which the SDKs get in their form through `/flags`. */
export interface RecordingOptions {
  capture_console_log_opt_in?: boolean | null
  capture_performance_opt_in?: boolean | null
  session_recording_sample_rate?: string | null
  session_recording_minimum_duration_milliseconds?: number | null
  session_recording_network_payload_capture_config?: { recordHeaders?: boolean; recordBody?: boolean } | null
  session_recording_masking_config?: MaskingConfig | null
  session_replay_config?: { record_canvas?: boolean } | null
  session_recording_url_trigger_config?: UrlRule[] | null
  session_recording_url_blocklist_config?: UrlRule[] | null
  session_recording_event_trigger_config?: string[] | null
  /** `all` if missing. */
  session_recording_trigger_match_type_config?: 'any' | 'all' | null
  session_recording_linked_flag?: LinkedFlag | null
  /** Newer than the five above. SDKs that know them look at nothing else. */
  session_recording_trigger_groups?: { version?: number; groups?: TriggerGroup[] } | null
  recording_domains?: string[] | null
}

export interface MaskingConfig {
  maskAllInputs?: boolean
  maskTextSelector?: string
  /** What is left out as a whole, such as pictures. */
  blockSelector?: string
  mobile?: { maskAllText?: boolean; maskAllImages?: boolean }
}

/** `url` is a regular expression of JavaScript, searched in the whole address. */
export interface UrlRule {
  url: string
  matching: 'regex'
}

export interface LinkedFlag {
  id: number
  key: string
  variant?: string | null
}

/** As PostHog stores it. Older ones can lack anything. */
export interface TriggerGroup {
  id?: string
  name?: string
  /** 0 to 1. */
  sampleRate?: number
  minDurationMs?: number
  conditions?: { matchType?: string; events?: unknown[]; urls?: Partial<UrlRule>[]; flag?: unknown }
}

/** The names of the variants of a flag, to choose one. */
export const flagVariantsQuery = (teamId: number, flagId: number) =>
  queryOptions({
    queryKey: ['flag-variants', teamId, flagId],
    queryFn: ({ signal }) =>
      request<{ filters?: { multivariate?: { variants?: { key: string }[] } | null } }>('GET', projectPath(teamId, `feature_flags/${flagId}/`), {
        signal,
      }).then(({ filters }) => filters?.multivariate?.variants?.map(({ key }) => key) ?? []),
    staleTime: 60_000,
  })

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
