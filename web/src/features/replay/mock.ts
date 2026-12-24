import type { QueryNode } from '@/api/query'
import { discussions } from '@/features/discussion/mock'
import { cursorPage, fail, type MockFeature } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Block, BuiltIn, Playlist, Recording, SessionProperties, Sharing } from './api'

const SECOND = 1000
const LENGTH = 60
const KINDS: BuiltIn[] = ['history', 'commented', 'shared', 'expiring']
const PAGES = ['/', '/pricing', '/checkout?step=2', '/docs/start']

function invent(index: number): Recording {
  const start = Date.now() - (index * 95 + 20) * 60 * SECOND
  const iso = (time: number) => new Date(time).toISOString()
  const errors = index % 4 === 0 ? 1 : 0
  return {
    id: `session-${index}`,
    distinct_id: index % 5 === 0 ? `anna${index}@example.com` : `visitor-${1000 + index}`,
    person_id: `00000000-0000-4000-8000-00000000${1000 + index}`,
    start_time: iso(start),
    end_time: iso(start + LENGTH * SECOND),
    recording_duration: LENGTH + index * 7,
    active_seconds: 20 + ((index * 13) % 30),
    inactive_seconds: 30,
    start_url: `https://shop.example.com${PAGES[index % PAGES.length]}`,
    click_count: (index * 7) % 23,
    keypress_count: (index * 5) % 41,
    mouse_activity_count: 120,
    console_log_count: 3,
    console_warn_count: 1,
    console_error_count: errors,
    event_count: 90,
    block_count: 3,
    size: 48_000,
    snapshot_source: 'web',
    ongoing: false,
    activity_score: (index * 31) % 100,
    viewed: false,
    viewers: index === 2 ? ['Kim Sample'] : [],
    expires_at: iso(start + 30 * 86_400 * SECOND),
  }
}

const invented = (): Playlist[] => [
  {
    short_id: 'pl-errors',
    name: 'Broken checkouts',
    description: 'For the payment team.',
    filters: {},
    recording_count: 0,
    pinned: true,
    created_by: 2,
    created_by_name: 'Kim Sample',
    created_at: new Date(Date.now() - 86_400 * SECOND).toISOString(),
    updated_at: new Date(Date.now() - 3_600 * SECOND).toISOString(),
  },
  {
    short_id: 'pl-saved',
    name: 'Long and with errors',
    description: '',
    filters: { search: { errors: true, from: '-7d', min: 90 } },
    recording_count: 0,
    created_by: 2,
    created_by_name: 'Kim Sample',
    created_at: new Date(Date.now() - 3 * 86_400 * SECOND).toISOString(),
  },
  {
    // As it is after a move from PostHog.
    short_id: 'pl-posthog',
    name: 'Slow checkouts',
    description: '',
    filters: {
      date_from: '-14d',
      date_to: null,
      duration: [{ type: 'recording', key: 'active_seconds', operator: 'gt', value: 25 }],
      filter_test_accounts: true,
      filter_group: {
        type: 'AND',
        values: [
          {
            type: 'AND',
            values: [
              { type: 'person', key: 'plan', operator: 'exact', value: ['pro'] },
              { type: 'actions', id: 4, name: 'Signed up' },
              { type: 'recording', key: 'snapshot_source', operator: 'exact', value: ['web'] },
            ],
          },
          {
            type: 'OR',
            values: [
              { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] },
              { type: 'event', key: '$browser', operator: 'exact', value: ['Safari'] },
            ],
          },
        ],
      },
      order: 'start_time',
    },
    recording_count: 0,
    created_by: null,
    created_at: new Date(Date.now() - 2 * 86_400 * SECOND).toISOString(),
  },
]

/** Tests can look at this and change it: `replay(world).recordings`. */
export const replay = mockState(() => ({
  recordings: Array.from({ length: 60 }, (_, index) => invent(index)),
  playlists: invented(),
  /** Those that somebody can still bring back. */
  deleted: [] as Playlist[],
  /** The last one first. */
  history: [] as string[],
  items: new Map<string, string[]>([['pl-errors', ['session-0', 'session-4']]]),
  /** By the id of the recording. */
  sharing: new Map<string, Sharing>(),
  /** Links that need a pass, as `Bearer pass`. */
  locked: new Set<string>(),
}))

type Line = [windowId: string, event: { type: number; timestamp: number; data: unknown }]

/** An invented visit of a small shop: a click, some typing, a long pause, and an error. */
function events(recording: Recording): Line[] {
  const start = Date.parse(recording.start_time)
  const lines: Line[] = []
  const add = (seconds: number, type: number, data: unknown) =>
    lines.push(['window-1', { type, timestamp: start + Math.round(seconds * SECOND), data }])
  const text = (id: number, textContent: string) => ({ type: 3, id, textContent })
  const element = (id: number, tagName: string, style: string, childNodes: unknown[] = []) => ({
    type: 2,
    id,
    tagName,
    attributes: { style },
    childNodes,
  })
  const picture = (seconds: number) => {
    add(seconds, 4, { href: recording.start_url, width: 1000, height: 640 })
    add(seconds, 2, {
      initialOffset: { top: 0, left: 0 },
      node: {
        type: 0,
        id: 1,
        childNodes: [
          { type: 1, id: 2, name: 'html', publicId: '', systemId: '' },
          element(3, 'html', '', [
            element(4, 'head', ''),
            element(5, 'body', 'margin:0;font:18px sans-serif;background:#fbf7ef;color:#23303b', [
              element(6, 'header', 'padding:24px 40px;background:#23303b;color:#fff', [text(7, 'Harbour Coffee')]),
              element(8, 'main', 'padding:40px', [
                element(9, 'h1', '', [text(10, 'Beans of the month')]),
                element(11, 'input', 'display:block;padding:12px;font:inherit;width:320px'),
                element(12, 'button', 'margin-top:24px;padding:14px 28px;font:inherit', [text(13, 'Order now')]),
              ]),
            ]),
          ]),
        ],
      },
    })
  }
  const move = (seconds: number, x: number, y: number) =>
    add(seconds, 3, { source: 1, positions: [{ x, y, id: 12, timeOffset: 0 }] })
  picture(0)
  for (let step = 1; step <= 20; step++) move(step / 4, 700 - step * 25, 100 + step * 14)
  add(6, 3, { source: 2, type: 2, id: 11, x: 180, y: 220 })
  for (let step = 1; step <= 8; step++) add(6 + step / 3, 3, { source: 5, id: 11, text: '*'.repeat(step), isChecked: false })
  add(9, 6, { plugin: 'rrweb/console@1', payload: { level: 'log', payload: ['"Basket opened"'], trace: [] } })
  add(10, 6, {
    plugin: 'rrweb/network@1',
    payload: { requests: [{ name: 'https://shop.example.com/api/basket', entryType: 'resource', initiatorType: 'fetch', method: 'GET', status: 200, duration: 84, timestamp: start + 10 * SECOND }] },
  })
  picture(40)
  for (let step = 1; step <= 20; step++) move(41 + step / 4, 200 + step, 380 - step)
  add(47, 3, { source: 2, type: 2, id: 12, x: 220, y: 360 })
  add(48, 6, {
    plugin: 'rrweb/network@1',
    payload: { requests: [{ name: 'https://shop.example.com/api/orders', entryType: 'resource', initiatorType: 'fetch', method: 'POST', status: 500, duration: 412, timestamp: start + 48 * SECOND }] },
  })
  add(48.5, 6, { plugin: 'rrweb/console@1', payload: { level: 'error', payload: ['"Order failed: no answer from the bank"'], trace: ['at order (shop.js:12:4)'] } })
  add(49, 3, { source: 0, adds: [], removes: [], attributes: [], texts: [{ id: 13, value: 'Something went wrong' }] })
  move(52, 300, 300)
  return lines
}

function blocksOf(recording: Recording): Block[] {
  const start = Date.parse(recording.start_time)
  const at = (seconds: number) => new Date(start + seconds * SECOND).toISOString()
  return [
    [0, 10],
    [40, 47],
    [48, 52],
  ].map(([from = 0, to = 0], index) => ({
    id: `block-${index}`,
    window_id: 'window-1',
    first_timestamp: at(from),
    last_timestamp: at(to),
    event_count: 30,
    size: 300_000,
    is_missing: false,
  }))
}

const ORDER = { duration: 'recording_duration', person: 'distinct_id' } as Record<string, string>

const line = (item: Line) => `${JSON.stringify(item)}\n`
function snapshots(recording: Recording, query: URLSearchParams) {
  const start = Number(query.get('start') ?? 0)
  const end = Number(query.get('end') ?? Infinity)
  const lines = events(recording).filter(([, { timestamp }]) => timestamp >= start && timestamp < end)
  return new Response(lines.map(line).join(''), { headers: { 'Content-Type': 'application/x-ndjson' } })
}

export const mock: MockFeature = (world) => {
  const state = replay(world)
  const sharing = (id: string | undefined): Sharing =>
    state.sharing.get(find(id).id) ?? { enabled: false, access_token: null, created_at: null, password_required: false, show_inspector: true }
  const share = (id: string | undefined, change: Partial<Sharing>) => {
    const next = { ...sharing(id), created_at: new Date().toISOString(), ...change }
    state.sharing.set(find(id).id, next)
    return next
  }
  const opened = (token: string | undefined, headers: Headers) => {
    const [id] = [...state.sharing].find(([, link]) => link.enabled && link.access_token === token) ?? []
    if (state.locked.has(token ?? '') && headers.get('Authorization') !== 'Bearer pass') {
      throw fail(403, 'permission_denied', 'You do not have permission to do this.')
    }
    return find(id)
  }
  const find = (id: string | undefined) => {
    const found = state.recordings.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const findPlaylist = (id: string | undefined) => {
    const found = state.playlists.find((item) => item.short_id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    const items = state.items.get(found.short_id) ?? []
    return { ...found, recording_count: items.length, watched_count: items.filter((item) => state.history.includes(item)).length }
  }
  /** With a comment that has this text, the newest first. */
  const commented = (text = ''): string[] => {
    const all = discussions(world).comments.filter(
      (item) => item.scope === 'Replay' && !item.deleted && item.content.toLowerCase().includes(text.toLowerCase()),
    )
    return [...new Set(all.map(({ item_id }) => item_id).reverse())]
  }
  const builtIn = (kind: BuiltIn): string[] =>
    kind === 'history'
      ? state.history
      : kind === 'commented'
        ? commented()
        : kind === 'shared'
          ? [...state.sharing].filter(([, link]) => link.enabled).map(([id]) => id)
          : state.recordings.slice(-3).map(({ id }) => id)
  const change = (id: string | undefined, next: (items: string[]) => string[]) => {
    const { short_id } = findPlaylist(id)
    const before = state.items.get(short_id) ?? []
    const after = [...new Set(next(before))]
    state.items.set(short_id, after)
    return { changed_count: Math.abs(after.length - before.length) }
  }
  const ids = (body: Record<string, unknown>) => body.session_recording_ids as string[]
  const remove = (ids: string[]) => {
    const before = state.recordings.length
    state.recordings = state.recordings.filter(({ id }) => !ids.includes(id))
    for (const [id, items] of state.items) state.items.set(id, items.filter((item) => !ids.includes(item)))
    return before - state.recordings.length
  }

  const answer = (query: QueryNode) => {
    const { session, uuid } = (query.values ?? {}) as { session?: string; uuid?: string }
    if (session === undefined || uuid === undefined) return undefined
    return { results: [[JSON.stringify({ $current_url: 'https://shop.example.com/checkout?step=2', $browser: 'Firefox', uuid })]] }
  }
  answerQueries(world, 'replay', { HogQLQuery: answer })

  return {
    'GET /api/projects/:team/session_recordings': (request) => {
      const { query } = request
      const number = (name: string, fallback: number) => Number(query.get(name) ?? fallback)
      const order = query.get('order') ?? 'start_time'
      const key = (ORDER[order] ?? order) as keyof Recording
      const direction = query.get('direction') === 'asc' ? 1 : -1
      const found = state.recordings
        .filter(
          (item) =>
            item.recording_duration >= number('duration_min', 0) &&
            item.recording_duration <= number('duration_max', Infinity) &&
            item.active_seconds >= number('active_seconds_min', 0) &&
            item.console_error_count >= number('console_errors_min', 0) &&
            (query.get('person_id') ?? item.person_id) === item.person_id &&
            (query.get('distinct_id') ?? item.distinct_id) === item.distinct_id &&
            item.click_count >= number('click_count_min', 0) &&
            item.keypress_count >= number('keypress_count_min', 0) &&
            item.mouse_activity_count >= number('mouse_activity_count_min', 0) &&
            (query.get('commented') !== 'true' || commented().includes(item.id)) &&
            (!query.has('comment_text') || commented(query.get('comment_text') ?? '').includes(item.id)) &&
            !(query.get('hide_viewed') === 'mine' && item.viewed) &&
            !(query.get('hide_viewed') === 'anybody' && (item.viewed || (item.viewers?.length ?? 0) > 0)) &&
            (item.start_url ?? '').includes(query.get('url') ?? ''),
        )
        .sort((a, b) => ((a[key] ?? 0) < (b[key] ?? 0) ? -direction : direction))
      const after = Number(query.get('after') ?? 0)
      query.set('cursor', String(after))
      const { results, next } = cursorPage(request, found, 25)
      return { results, next: next === null ? null : String(after + 25) }
    },
    'POST /api/projects/:team/session_recordings/bulk_delete': ({ body }) => ({ deleted_count: remove(ids(body)) }),
    'POST /api/projects/:team/session_recordings/viewed': ({ body }) => {
      const changed = ids(body)
      state.history = [...(body.viewed === true ? changed : []), ...state.history.filter((id) => !changed.includes(id))]
      state.recordings = state.recordings.map((item) => (changed.includes(item.id) ? { ...item, viewed: body.viewed === true } : item))
    },
    'POST /api/projects/:team/session_recordings/batch_check_exists': ({ body }) => ({
      results: Object.fromEntries((body.session_ids as string[]).map((id) => [id, state.recordings.some((item) => item.id === id)])),
    }),
    'GET /api/projects/:team/session_recordings/live': () => ({ count: state.recordings.filter(({ ongoing }) => ongoing).length }),
    'GET /api/projects/:team/session_recordings/properties': ({ query }) => {
      const facts = (id: string): SessionProperties => ({
        $browser: Number(id.split('-')[1]) % 2 === 0 ? 'Chrome' : 'Firefox',
        $browser_version: 143,
        $os: 'Mac OS X',
        $device_type: 'Desktop',
        $geoip_country_code: 'DE',
        $geoip_country_name: 'Germany',
        $geoip_city_name: 'Hamburg',
        $timezone: 'Europe/Berlin',
        $referring_domain: '$direct',
      })
      return { results: Object.fromEntries((JSON.parse(query.get('session_ids') ?? '[]') as string[]).map((id) => [id, facts(id)])) }
    },
    'GET /api/projects/:team/session_recordings/built_in_playlists': () => ({
      results: KINDS.map((kind) => {
        const all = builtIn(kind)
        return { kind, recording_count: all.length, watched_count: all.filter((id) => state.history.includes(id)).length }
      }),
    }),
    'GET /api/projects/:team/session_recordings/built_in_playlists/:kind/recordings': ({ params }) => ({
      results: builtIn(params.kind as BuiltIn).flatMap((id) => state.recordings.filter((item) => item.id === id)),
    }),
    'GET /api/projects/:team/session_recordings/playlists': ({ query }) => {
      const session = query.get('session_id')
      return {
        results: state.playlists.map(({ short_id }) => ({
          ...findPlaylist(short_id),
          contains: session === null ? null : (state.items.get(short_id) ?? []).includes(session),
        })),
      }
    },
    'POST /api/projects/:team/session_recordings/playlists': ({ body: { copy_of, ...body } }) => {
      const source = typeof copy_of === 'string' ? findPlaylist(copy_of) : undefined
      const now = new Date().toISOString()
      const playlist = {
        description: source?.description ?? '',
        filters: source?.filters ?? {},
        pinned: false,
        ...body,
        short_id: `pl-${state.playlists.length + state.deleted.length + 1}`,
        recording_count: 0,
        created_by: 1,
        created_by_name: world.user.name,
        created_at: now,
        updated_at: now,
      } as unknown as Playlist
      state.playlists.push(playlist)
      if (source) state.items.set(playlist.short_id, [...(state.items.get(source.short_id) ?? [])])
      return findPlaylist(playlist.short_id)
    },
    'GET /api/projects/:team/session_recordings/playlists/:id': ({ params }) => findPlaylist(params.id),
    'PATCH /api/projects/:team/session_recordings/playlists/:id': ({ params, body: { deleted, ...body } }) => {
      if (deleted === false) {
        state.playlists.push(...state.deleted.filter(({ short_id }) => short_id === params.id))
        state.deleted = state.deleted.filter(({ short_id }) => short_id !== params.id)
      }
      findPlaylist(params.id)
      const next = { ...body, updated_at: new Date().toISOString() }
      state.playlists = state.playlists.map((item) => (item.short_id === params.id ? { ...item, ...next } : item))
      return findPlaylist(params.id)
    },
    'DELETE /api/projects/:team/session_recordings/playlists/:id': ({ params }) => {
      state.deleted.push(findPlaylist(params.id))
      state.playlists = state.playlists.filter(({ short_id }) => short_id !== params.id)
    },
    'POST /api/projects/:team/session_recordings/playlists/:id/recordings/bulk_add': ({ params, body }) =>
      change(params.id, (items) => [...items, ...ids(body)]),
    'POST /api/projects/:team/session_recordings/playlists/:id/recordings/bulk_remove': ({ params, body }) =>
      change(params.id, (items) => items.filter((id) => !ids(body).includes(id))),
    'GET /api/projects/:team/session_recordings/playlists/:id/recordings': ({ params }) => ({
      results: (state.items.get(params.id ?? '') ?? []).map(find),
      next: null,
    }),
    'PUT /api/projects/:team/session_recordings/playlists/:id/recordings/:session': ({ params }) => {
      change(params.id, (items) => [...items, find(params.session).id])
    },
    'DELETE /api/projects/:team/session_recordings/playlists/:id/recordings/:session': ({ params }) => {
      change(params.id, (items) => items.filter((id) => id !== params.session))
    },
    'GET /api/projects/:team/session_recordings/:id': ({ params }) => find(params.id),
    'GET /api/projects/:team/session_recordings/:id/blocks': ({ params }) => ({ results: blocksOf(find(params.id)), next: null }),
    'GET /api/projects/:team/session_recordings/:id/snapshots': ({ params, query }) => snapshots(find(params.id), query),
    'GET /api/projects/:team/session_recordings/:id/events': ({ params }) => {
      const { start_time, distinct_id } = find(params.id)
      const url = 'https://shop.example.com/checkout?step=2'
      const rows = [
        ['e1', '$pageview', 0.2, '', '/checkout'],
        ['e2', '$autocapture', 6, 'Email', ''],
        ['e3', 'order placed', 47, '', '€ 24.00'],
        ['e4', '$exception', 49, 'Order failed', ''],
      ] as const
      const results = rows.map(([uuid, event, seconds, text, primary]) => {
        const timestamp = new Date(Date.parse(start_time) + seconds * SECOND).toISOString()
        return { uuid, event, timestamp, distinct_id, url, text, primary }
      })
      return { results, next: null }
    },
    'GET /api/projects/:team/session_recordings/:id/console': ({ params, query }) => {
      const { start_time } = find(params.id)
      const at = (seconds: number) => new Date(Date.parse(start_time) + seconds * SECOND).toISOString()
      const all = [
        { timestamp: at(9), level: 'info', message: 'Basket opened' },
        { timestamp: at(48.5), level: 'error', message: 'Order failed: no answer from the bank' },
      ]
      const search = (query.get('search') ?? '').toLowerCase()
      return { results: all.filter(({ message }) => message.toLowerCase().includes(search)), next: null }
    },
    'GET /api/projects/:team/session_recordings/:id/sharing': ({ params }) => sharing(params.id),
    'PATCH /api/projects/:team/session_recordings/:id/sharing': ({ params, body }) =>
      share(params.id, { ...(body as { enabled: boolean; password_required?: boolean; show_inspector?: boolean }), access_token: sharing(params.id).access_token ?? `link-${params.id}` }),
    'POST /api/projects/:team/session_recordings/:id/sharing/refresh': ({ params }) =>
      share(params.id, { enabled: true, access_token: `${sharing(params.id).access_token}-new` }),
    'GET /api/shared_recordings/:token': ({ params, headers }) => {
      const { start_time, end_time, recording_duration, active_seconds, snapshot_source } = opened(params.token, headers)
      return { start_time, end_time, recording_duration, active_seconds, snapshot_source }
    },
    'GET /api/shared_recordings/:token/blocks': ({ params, headers }) => ({ results: blocksOf(opened(params.token, headers)), next: null }),
    'GET /api/shared_recordings/:token/snapshots': ({ params, query, headers }) => snapshots(opened(params.token, headers), query),
  }
}
