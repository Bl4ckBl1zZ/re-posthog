import { eventStream, fail, type MockFeature, type MockRequest } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { LiveEvent } from './api'
import type { SavedView } from './views'

const NAMES = ['$pageview', '$autocapture', 'product viewed', 'added to cart', 'order placed', '$pageleave']
const PATHS = ['/', '/products/lamp', '/cart', '/checkout', '/account/orders']

/** Ten events in a row are one session. The id has the time in front, as those of the SDKs. */
export const sessionOf = (index: number) => `0195ffff-0000-7000-8000-${String(Math.floor(index / 10)).padStart(12, '0')}`

export function makeEvent(index: number): LiveEvent {
  return {
    uuid: `0195cccc-0000-7000-8000-${String(index).padStart(12, '0')}`,
    event: NAMES[index % NAMES.length] ?? '$pageview',
    distinct_id: `user-${(index * 7) % 23}`,
    timestamp: new Date(Date.UTC(2026, 11, 22, 13, 0, index)).toISOString(),
    properties: {
      $browser: 'Chrome',
      $os: 'Windows',
      $current_url: `https://shop.example.com${PATHS[index % PATHS.length] ?? '/'}`,
      $lib: 'web',
      $session_id: sessionOf(index),
      amount: index * 10,
    },
  }
}

/** Sends a first batch at once, then one event every half second. */
async function* events(name: string | null, person: string | null, properties: Record<string, unknown>): AsyncGenerator<LiveEvent> {
  for (let index = 0; ; index++) {
    if (index >= 40) await new Promise((resolve) => setTimeout(resolve, 500))
    const event = makeEvent(index)
    if (name !== null && event.event !== name) continue
    if (person !== null && event.distinct_id !== person) continue
    if (!Object.entries(properties).every(([key, value]) => [value].flat().includes(event.properties[key]))) continue
    yield event
  }
}

/** How many events are stored. */
export const stored = mockState(() => ({ count: 250 }))

export const makeView = (id: string, change: Partial<SavedView> = {}): SavedView => ({
  id,
  context: 'events',
  name: `View ${id}`,
  columns: ['event'],
  filters: {},
  order_by: null,
  is_shared: false,
  can_edit: true,
  created_by: 'Ada',
  created_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-01T10:00:00Z',
  ...change,
})
export const savedViews = mockState(() => ({ views: [] as SavedView[] }))

interface MockQuery {
  select: string[]
  event?: string
  properties?: { type: string; key: string; value: unknown }[]
  where?: string[]
  before?: string
  after?: string
  offset?: number
  orderBy?: string[]
  limit: number
}

const chainOf = ({ event }: LiveEvent) => (event === '$autocapture' ? 'button.btn:text="Buy now"nth-child="1"nth-of-type="1";div:nth-child="2"nth-of-type="1"' : '')

function columnOf(event: LiveEvent, column: string): unknown {
  const code = column.split('--')[0]?.trim() ?? ''
  if (code === '*') return { ...event, created_at: event.timestamp, elements_chain: chainOf(event) }
  if (code === 'elements_chain') return chainOf(event)
  const person = `0195eeee-0000-7000-8000-${event.distinct_id.slice(5).padStart(12, '0')}`
  const email = `${event.distinct_id}@example.com`
  if (code === 'person') return { uuid: person, properties: { email, plan: 'team' }, created_at: '2026-11-02T08:00:00Z', distinct_id: event.distinct_id }
  if (code === 'person_display_name') return { display_name: email, id: person, distinct_id: event.distinct_id }
  if (code.startsWith('coalesce')) return event.properties.$current_url
  if (code.startsWith('properties.')) return event.properties[code.slice(11)] ?? null
  if (code === 'wrong') throw fail(400, 'invalid_hogql', 'In `select`, `wrong`: There is no column `wrong`.', 'query')
  return event[code as keyof LiveEvent] ?? null
}

interface MockSession {
  id: string
  events: LiveEvent[]
}

function sessionColumn({ id, events }: MockSession, column: string): unknown {
  const [first, last] = [events[0], events.at(-1)]
  const count = (name: string) => events.filter(({ event }) => event === name).length
  const urls = [...new Set(events.map(({ properties }) => properties.$current_url))]
  switch (column.split('--')[0]?.trim()) {
    case 'session_id':
      return id
    case 'distinct_id':
      return last?.distinct_id
    case '$start_timestamp':
      return first?.timestamp
    case '$end_timestamp':
      return last?.timestamp
    case '$session_duration':
      return (Date.parse(last?.timestamp ?? '') - Date.parse(first?.timestamp ?? '')) / 1000
    case '$pageview_count':
      return count('$pageview')
    case '$autocapture_count':
      return count('$autocapture')
    case '$screen_count':
      return 0
    case '$num_uniq_urls':
      return urls.length
    case '$urls':
      return urls
    case '$entry_current_url':
      return urls[0]
    case '$is_bounce':
      return false
    case '$channel_type':
      return 'Direct'
    default:
      return null
  }
}

const inSession = (where: string[] = []) => where.map((text) => /^\$?session_id = '(.*)'$/.exec(text)?.[1]).find(Boolean)

export const mock: MockFeature = (world) => {
  const all = () => Array.from({ length: stored(world).count }, (_, index) => makeEvent(index))
  const viewOf = ({ params }: MockRequest) => {
    const view = savedViews(world).views.find(({ id }) => id === params.id)
    if (!view) throw fail(404, 'not_found', 'Not found.')
    if (!view.can_edit) throw fail(403, 'permission_denied', 'Only the one who made it can change it.')
    return view
  }
  answerQueries(world, 'events', {
    SessionsQuery: (node) => {
      const query = node as unknown as MockQuery
      const wanted = inSession(query.where)
      const sessions = new Map<string, LiveEvent[]>()
      for (const event of all()) {
        const id = String(event.properties.$session_id)
        sessions.set(id, [...(sessions.get(id) ?? []), event])
      }
      const found = [...sessions]
        .map(([id, events]) => ({ id, events }))
        .filter(({ id, events }) => (wanted === undefined || id === wanted) && (!query.event || events.some(({ event }) => event === query.event)))
      if (!query.orderBy?.[0]?.endsWith('ASC')) found.reverse()
      const from = query.offset ?? 0
      return {
        columns: query.select,
        results: found.slice(from, from + query.limit).map((session) => query.select.map((column) => sessionColumn(session, column))),
        hasMore: found.length > from + query.limit,
      }
    },
    EventsQuery: (node) => {
      const query = node as unknown as MockQuery
      const session = inSession(query.where)
      const id = /^uuid = '(.*)'$/.exec(query.where?.[0] ?? '')?.[1]
      const key = (event: LiveEvent) => `${event.timestamp}|${event.uuid}`
      const oldestFirst = query.orderBy?.[0]?.endsWith('ASC') ?? false
      const sorted = all()
      if (!oldestFirst) sorted.reverse()
      const cursor = [query.before, query.after].find((limit) => limit?.includes('|'))
      const found = sorted.filter(
        (event) =>
          (id === undefined || event.uuid === id) &&
          (session === undefined || event.properties.$session_id === session) &&
          (!query.event || event.event === query.event) &&
          (query.properties ?? []).every(({ key, value }) => [value].flat().map(String).includes(String(event.properties[key]))) &&
          (!cursor || (oldestFirst ? key(event) > cursor : key(event) < cursor)),
      )
      if (query.select.some((column) => column.startsWith('count()'))) {
        const names = [...new Set(found.map(({ event }) => event))]
        const isTotal = query.select.length === 1
        const counted = isTotal ? [[found.length]] : names.map((name) => query.select.map((column) => (column.startsWith('count()') ? found.filter(({ event }) => event === name).length : name)))
        return { columns: query.select, results: counted, hasMore: false }
      }
      return {
        columns: query.select,
        results: found.slice(query.offset ?? 0, (query.offset ?? 0) + query.limit).map((event) => query.select.map((column) => columnOf(event, column))),
        hasMore: found.length > (query.offset ?? 0) + query.limit,
      }
    },
  })
  return {
    'GET /api/projects/:team/live_events/': ({ query }) =>
      eventStream(events(query.get('event'), query.get('distinct_id'), JSON.parse(query.get('properties') ?? '{}') as Record<string, unknown>)),
    'GET /api/projects/:team/saved_views/': ({ query }) => savedViews(world).views.filter(({ context }) => context === query.get('context')),
    'POST /api/projects/:team/saved_views/': ({ body }) => {
      const { views } = savedViews(world)
      if (views.some(({ name, context }) => name === body.name && context === body.context)) throw fail(400, 'invalid_input', 'There is already a view with this name.', 'name')
      const view = makeView(`view-${views.length + 1}`, body as Partial<SavedView>)
      views.push(view)
      return Response.json(view, { status: 201 })
    },
    'PATCH /api/projects/:team/saved_views/:id/': (request) => Object.assign(viewOf(request), request.body),
    'DELETE /api/projects/:team/saved_views/:id/': (request) => {
      const view = viewOf(request)
      savedViews(world).views = savedViews(world).views.filter((other) => other !== view)
      return new Response(null, { status: 204 })
    },
  }
}
