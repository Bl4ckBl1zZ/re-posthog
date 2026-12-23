import { eventStream, fail, type MockFeature } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { LiveEvent } from './api'

const NAMES = ['$pageview', '$autocapture', 'product viewed', 'added to cart', 'order placed', '$pageleave']
const PATHS = ['/', '/products/lamp', '/cart', '/checkout', '/account/orders']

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
      amount: index * 10,
    },
  }
}

/** Sends a first batch at once, then one event every half second. */
async function* events(name: string | null, person: string | null): AsyncGenerator<LiveEvent> {
  for (let index = 0; ; index++) {
    if (index >= 40) await new Promise((resolve) => setTimeout(resolve, 500))
    const event = makeEvent(index)
    if (name !== null && event.event !== name) continue
    if (person !== null && event.distinct_id !== person) continue
    yield event
  }
}

/** How many events are stored. */
export const stored = mockState(() => ({ count: 250 }))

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

function columnOf(event: LiveEvent, column: string): unknown {
  const code = column.split('--')[0]?.trim() ?? ''
  if (code === '*') return { ...event, created_at: event.timestamp, elements_chain: '' }
  const person = `0195eeee-0000-7000-8000-${event.distinct_id.slice(5).padStart(12, '0')}`
  const email = `${event.distinct_id}@example.com`
  if (code === 'person') return { uuid: person, properties: { email, plan: 'team' }, created_at: '2026-11-02T08:00:00Z', distinct_id: event.distinct_id }
  if (code === 'person_display_name') return { display_name: email, id: person, distinct_id: event.distinct_id }
  if (code.startsWith('coalesce')) return event.properties.$current_url
  if (code.startsWith('properties.')) return event.properties[code.slice(11)] ?? null
  if (code === 'wrong') throw fail(400, 'invalid_hogql', 'In `select`, `wrong`: There is no column `wrong`.', 'query')
  return event[code as keyof LiveEvent] ?? null
}

export const mock: MockFeature = (world) => {
  answerQueries(world, 'events', {
    EventsQuery: (node) => {
      const query = node as unknown as MockQuery
      // Lists of events on other pages.
      if ('personId' in node || 'fixedProperties' in node) return undefined
      const id = /^uuid = '(.*)'$/.exec(query.where?.[0] ?? '')?.[1]
      const key = (event: LiveEvent) => `${event.timestamp}|${event.uuid}`
      const oldestFirst = query.orderBy?.[0]?.endsWith('ASC') ?? false
      const all = Array.from({ length: stored(world).count }, (_, index) => makeEvent(index))
      if (!oldestFirst) all.reverse()
      const cursor = [query.before, query.after].find((limit) => limit?.includes('|'))
      const found = all.filter(
        (event) =>
          (id === undefined || event.uuid === id) &&
          (!query.event || event.event === query.event) &&
          (query.properties ?? []).every(({ key, value }) => [value].flat().map(String).includes(String(event.properties[key]))) &&
          (!cursor || (oldestFirst ? key(event) > cursor : key(event) < cursor)),
      )
      return {
        columns: query.select,
        results: found.slice(query.offset ?? 0, (query.offset ?? 0) + query.limit).map((event) => query.select.map((column) => columnOf(event, column))),
        hasMore: found.length > (query.offset ?? 0) + query.limit,
      }
    },
  })
  return {
    'GET /api/projects/:team/live_events/': ({ query }) =>
      eventStream(events(query.get('event'), query.get('distinct_id'))),
  }
}
