import { eventStream, type MockFeature } from '@/testing/mock'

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

export const mock: MockFeature = () => ({
  'GET /api/projects/:team/live_events/': ({ query }) =>
    eventStream(events(query.get('event'), query.get('distinct_id'))),
})
