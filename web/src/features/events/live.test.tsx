import { act, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'

import { makeEvent } from './mock'
import { parseLiveEvent } from './api'
import { toStreamFilter } from './live-page'
import { MAX_EVENTS } from './use-live-events'

const LIVE = '/project/1/activity/live'
const encoder = new TextEncoder()

afterEach(() => {
  vi.restoreAllMocks()
})

/** Puts a stream in the hands of the test in front of the fake server. */
function takeStream(app: ReturnType<typeof renderApp>) {
  const streams: { query: URLSearchParams; signal: AbortSignal; send: (...values: unknown[]) => void; end: () => void }[] = []
  const server = globalThis.fetch as (request: Request) => Promise<Response>
  vi.stubGlobal('fetch', (request: Request) => {
    const url = new URL(request.url)
    if (!url.pathname.endsWith('/live_events/')) return server(request)
    let out: ReadableStreamDefaultController<Uint8Array> | undefined
    const body = new ReadableStream<Uint8Array>({ start: (controller) => void (out = controller) })
    streams.push({
      query: url.searchParams,
      signal: request.signal,
      send: (...values) => out?.enqueue(encoder.encode(values.map((v) => `data: ${typeof v === 'string' ? v : JSON.stringify(v)}\n\n`).join(''))),
      end: () => out?.close(),
    })
    return Promise.resolve(new Response(body))
  })
  return { ...app, streams }
}

const start = async () => {
  const app = takeStream(renderApp(LIVE))
  await waitFor(() => expect(app.streams).toHaveLength(1))
  return app
}
const counter = () => screen.getByText(/events? since/).textContent

test('one odd event does not take the page down', async () => {
  const { streams } = await start()
  act(() =>
    streams[0]?.send(
      { ...makeEvent(1), uuid: 'a', timestamp: 'yesterday' },
      { ...makeEvent(1), uuid: 'b', distinct_id: { a: 1 } },
      { ...makeEvent(1), uuid: 'c', distinct_id: 42, properties: null },
      { ...makeEvent(1), uuid: 'd', timestamp: null },
      { ...makeEvent(1), uuid: 'e', properties: [1] },
    ),
  )
  await waitFor(() => expect(counter()).toMatch(/^5 /))
  expect(screen.queryByText('This page could not be shown')).toBeNull()
})

test('parses ids and times of any kind', () => {
  const parse = (value: object) => parseLiveEvent(JSON.stringify({ uuid: 'a', event: 'b', ...value }))
  expect(parse({ distinct_id: 42 })?.distinct_id).toBe('42')
  expect(parse({ distinct_id: { a: 1 } })?.distinct_id).toBe('{"a":1}')
  expect(parse({ properties: [1] })?.properties).toEqual({})
  expect(Number.isNaN(Date.parse(parse({ timestamp: 'yesterday' })?.timestamp ?? ''))).toBe(false)
})

test('the stream closes when the page is left', async () => {
  const { streams, router } = await start()
  expect(streams[0]?.signal.aborted).toBe(false)
  await act(() => router.navigate({ to: '/project/$teamId/insights', params: { teamId: 1 } }))
  await screen.findByRole('heading', { level: 1, name: 'Insights' })
  expect(streams[0]?.signal.aborted).toBe(true)
})

test('an event that comes again after a reconnect is listed once', async () => {
  const { streams } = await start()
  act(() => streams[0]?.send(makeEvent(1), makeEvent(2)))
  await waitFor(() => expect(counter()).toMatch(/^2 /))
  act(() => streams[0]?.end())
  await waitFor(() => expect(streams).toHaveLength(2), { timeout: 4000 })
  act(() => streams[1]?.send(makeEvent(2), makeEvent(3), makeEvent(3)))
  await waitFor(() => expect(counter()).toMatch(/^3 /))
})

test('keeps a limited number of events', async () => {
  const { streams } = await start()
  act(() => streams[0]?.send(...Array.from({ length: MAX_EVENTS + 300 }, (_, index) => makeEvent(index))))
  await waitFor(() => expect(counter()).toMatch(/^1,300 /))
  expect(screen.getByRole('table', { name: 'Live events' }).getAttribute('aria-rowcount')).toBe(String(MAX_EVENTS + 1))
})

test('a filter that looks like a number stays in the address', async () => {
  const app = takeStream(renderApp(`${LIVE}?person=12345678901234567890&event=1e5`))
  await waitFor(() => expect(app.streams).toHaveLength(1))
  expect(app.streams[0]?.query.get('distinct_id')).toBe('12345678901234567890')
  expect(app.streams[0]?.query.get('event')).toBe('1e5')
  expect(screen.getByLabelText<HTMLInputElement>('Distinct ID').value).toBe('12345678901234567890')
  await waitFor(() => expect(app.router.state.location.href).toContain('person=12345678901234567890'))
})

test('narrows the stream down by properties, and stops while nobody looks', async () => {
  const filters = [
    { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] },
    { type: 'event', key: 'amount', operator: 'gt', value: 5 },
  ] as const
  expect(toStreamFilter(filters.map((filter) => ({ ...filter, value: Array.isArray(filter.value) ? [...filter.value] : filter.value })) as Parameters<typeof toStreamFilter>[0])).toBe('{"$browser":["Chrome"]}')
  const app = takeStream(renderApp(`${LIVE}?filters=${encodeURIComponent(JSON.stringify(filters))}`))
  await waitFor(() => expect(app.streams).toHaveLength(1))
  expect(app.streams[0]?.query.get('properties')).toBe('{"$browser":["Chrome"]}')
  expect(await screen.findByText(/can only be filtered with/)).toBeTruthy()
  const look = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
  act(() => void document.dispatchEvent(new Event('visibilitychange')))
  await waitFor(() => expect(app.streams[0]?.signal.aborted).toBe(true))
  look.mockReturnValue('visible')
  act(() => void document.dispatchEvent(new Event('visibilitychange')))
  await waitFor(() => expect(app.streams).toHaveLength(2))
})

test('counts the recordings that run now', async () => {
  renderApp(LIVE, (start) => {
    start.intercept = ({ path }) => (path.endsWith('/session_recordings/live') ? Response.json({ count: 3 }) : undefined)
  })
  expect(await screen.findByText('Recordings running: 3')).toBeTruthy()
})

test('a stream that was refused can be asked for again', async () => {
  const { user, world } = renderApp('/project/1/activity/live', (start) => {
    start.intercept = ({ path }) => (path.includes('live_events') ? fail(403, 'permission_denied', 'No access.') : undefined)
  })
  await screen.findByText('No access.')
  world.intercept = null
  await user.click(screen.getByRole('button', { name: 'Try again' }))
  await waitFor(() => expect(screen.getByText(/events since/).textContent).toMatch(/^4\d/))
})
