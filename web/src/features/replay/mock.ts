import { cursorPage, fail, type MockFeature } from '@/testing/mock'
import { queryAnswers } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Block, Playlist, Recording } from './api'

const SECOND = 1000
const LENGTH = 60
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
    expires_at: iso(start + 30 * 86_400 * SECOND),
  }
}

/** Tests can look at this and change it: `replay(world).recordings`. */
export const replay = mockState(() => ({
  recordings: Array.from({ length: 60 }, (_, index) => invent(index)),
  playlists: [
    {
      short_id: 'pl-errors',
      name: 'Broken checkouts',
      description: 'For the payment team.',
      filters: { search: { errors: true, from: '-7d' } },
      recording_count: 0,
      created_by: null,
      created_at: new Date(Date.now() - 86_400 * SECOND).toISOString(),
    },
  ] as Playlist[],
  items: new Map<string, string[]>([['pl-errors', ['session-0', 'session-4']]]),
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
    payload: { requests: [{ name: 'https://shop.example.com/api/basket', entryType: 'resource', method: 'GET', status: 200, duration: 84, timestamp: start + 10 * SECOND }] },
  })
  picture(40)
  for (let step = 1; step <= 20; step++) move(41 + step / 4, 200 + step, 380 - step)
  add(47, 3, { source: 2, type: 2, id: 12, x: 220, y: 360 })
  add(48, 6, {
    plugin: 'rrweb/network@1',
    payload: { requests: [{ name: 'https://shop.example.com/api/orders', entryType: 'resource', method: 'POST', status: 500, duration: 412, timestamp: start + 48 * SECOND }] },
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

export const mock: MockFeature = (world) => {
  const state = replay(world)
  const find = (id: string | undefined) => {
    const found = state.recordings.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const findPlaylist = (id: string | undefined) => {
    const found = state.playlists.find((item) => item.short_id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return { ...found, recording_count: state.items.get(found.short_id)?.length ?? 0 }
  }
  const remove = (ids: string[]) => {
    const before = state.recordings.length
    state.recordings = state.recordings.filter(({ id }) => !ids.includes(id))
    for (const [id, items] of state.items) state.items.set(id, items.filter((item) => !ids.includes(item)))
    return before - state.recordings.length
  }

  const { kinds } = queryAnswers(world)
  const others = kinds.HogQLQuery
  kinds.HogQLQuery = (query, teamId) => {
    const { session, uuid } = (query.values ?? {}) as { session?: string; uuid?: string }
    if (session === undefined) {
      if (!others) throw fail(400, 'invalid_input', 'HogQLQuery is not supported.', 'query')
      return others(query, teamId)
    }
    const start = Date.parse(find(session).start_time)
    const url = 'https://shop.example.com/checkout?step=2'
    if (uuid !== undefined) return { results: [[JSON.stringify({ $current_url: url, $browser: 'Firefox' })]] }
    return {
      results: [
        ['e1', '$pageview', start + 200, url, ''],
        ['e2', '$autocapture', start + 6 * SECOND, url, 'Email'],
        ['e3', 'order placed', start + 47 * SECOND, url, ''],
        ['e4', '$exception', start + 49 * SECOND, url, 'Order failed'],
      ],
    }
  }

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
            (item.start_url ?? '').includes(query.get('url') ?? ''),
        )
        .sort((a, b) => ((a[key] ?? 0) < (b[key] ?? 0) ? -direction : direction))
      const after = Number(query.get('after') ?? 0)
      query.set('cursor', String(after))
      const { results, next } = cursorPage(request, found, 25)
      return { results, next: next === null ? null : String(after + 25) }
    },
    'POST /api/projects/:team/session_recordings/bulk_delete': ({ body }) => ({ deleted_count: remove(body.session_recording_ids as string[]) }),
    'GET /api/projects/:team/session_recordings/playlists': () => ({ results: state.playlists.map(({ short_id }) => findPlaylist(short_id)) }),
    'POST /api/projects/:team/session_recordings/playlists': ({ body }) => {
      const playlist = {
        description: '',
        filters: {},
        ...body,
        short_id: `pl-${state.playlists.length + 1}`,
        recording_count: 0,
        created_by: null,
        created_at: new Date().toISOString(),
      } as unknown as Playlist
      state.playlists.push(playlist)
      return playlist
    },
    'GET /api/projects/:team/session_recordings/playlists/:id': ({ params }) => findPlaylist(params.id),
    'PATCH /api/projects/:team/session_recordings/playlists/:id': ({ params, body }) => {
      findPlaylist(params.id)
      state.playlists = state.playlists.map((item) => (item.short_id === params.id ? { ...item, ...body } : item))
      return findPlaylist(params.id)
    },
    'DELETE /api/projects/:team/session_recordings/playlists/:id': ({ params }) => {
      findPlaylist(params.id)
      state.playlists = state.playlists.filter(({ short_id }) => short_id !== params.id)
    },
    'GET /api/projects/:team/session_recordings/playlists/:id/recordings': ({ params }) => ({
      results: (state.items.get(params.id ?? '') ?? []).map(find),
      next: null,
    }),
    'PUT /api/projects/:team/session_recordings/playlists/:id/recordings/:session': ({ params }) => {
      const { short_id } = findPlaylist(params.id)
      state.items.set(short_id, [...new Set([...(state.items.get(short_id) ?? []), find(params.session).id])])
    },
    'DELETE /api/projects/:team/session_recordings/playlists/:id/recordings/:session': ({ params }) => {
      const { short_id } = findPlaylist(params.id)
      state.items.set(short_id, (state.items.get(short_id) ?? []).filter((id) => id !== params.session))
    },
    'GET /api/projects/:team/session_recordings/:id': ({ params }) => find(params.id),
    'GET /api/projects/:team/session_recordings/:id/blocks': ({ params }) => ({ results: blocksOf(find(params.id)), next: null }),
    'GET /api/projects/:team/session_recordings/:id/snapshots': ({ params, query }) => {
      const start = Number(query.get('start') ?? 0)
      const end = Number(query.get('end') ?? Infinity)
      const lines = events(find(params.id)).filter(([, { timestamp }]) => timestamp >= start && timestamp < end)
      return new Response(lines.map((line) => `${JSON.stringify(line)}\n`).join(''), {
        headers: { 'Content-Type': 'application/x-ndjson' },
      })
    },
  }
}
