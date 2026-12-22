import { expect, test, vi } from 'vitest'

import { api, unwrap } from './client'
import { followStream, readEventStream } from './event-stream'
import { ApiError, request } from './request'

const answer = (...responses: (Response | Error)[]) => {
  const fetch = vi.fn((_: Request) => {
    const next = responses.shift()
    return next instanceof Error || !next ? Promise.reject(next ?? new Error('no more answers')) : Promise.resolve(next)
  })
  vi.stubGlobal('fetch', fetch)
  return fetch
}

test('sends JSON and leaves out empty query values', async () => {
  const fetch = answer(Response.json({ id: 1 }))
  await expect(request('POST', '/api/x/', { body: { a: 1 }, query: { q: '', n: 0, u: undefined } })).resolves.toEqual({ id: 1 })
  const sent = fetch.mock.calls[0]?.[0]
  expect(sent?.url.endsWith('/api/x/?n=0')).toBe(true)
  await expect(sent?.json()).resolves.toEqual({ a: 1 })
})

test('an empty answer is undefined', async () => {
  answer(new Response(null, { status: 204 }), new Response('', { status: 200 }))
  await expect(request('DELETE', '/api/x/')).resolves.toBeUndefined()
  await expect(request('POST', '/api/x/')).resolves.toBeUndefined()
})

test('keeps code, text and field of an error', async () => {
  answer(Response.json({ type: 'validation_error', code: 'taken', detail: 'Taken.', attr: 'name' }, { status: 400 }))
  await expect(request('GET', '/api/x/')).rejects.toMatchObject({ status: 400, code: 'taken', message: 'Taken.', attr: 'name' })
})

test('an error without JSON still has a text for people', async () => {
  answer(new Response('<html>', { status: 502 }), new Error('offline'))
  await expect(request('GET', '/api/x/')).rejects.toMatchObject({ status: 502, message: /server had a problem/ })
  await expect(request('GET', '/api/x/')).rejects.toMatchObject({ status: 0, code: 'network' })
})

const stream = (...parts: string[]) =>
  new ReadableStream<Uint8Array>({
    start(controller) {
      for (const part of parts) controller.enqueue(new TextEncoder().encode(part))
      controller.close()
    },
  })

test('reads events that are split anywhere, and skips comments', async () => {
  const found: string[] = []
  for await (const data of readEventStream(stream(': hi\n\nda', 'ta: {"a"', ':1}\r\n\r', '\ndata: x\ndata: y\n\n', 'data: cut'))) {
    found.push(data)
  }
  expect(found).toEqual(['{"a":1}', 'x\ny'])
})

test('a stream reconnects when it ends and stops on a refusal', async () => {
  vi.useFakeTimers()
  answer(new Response(stream('data: 1\n\n')), new Error('offline'), Response.json({ detail: 'No.' }, { status: 403 }))
  const messages: string[] = []
  const states: string[] = []
  let last: ApiError | undefined
  const done = followStream('/s', { signal: new AbortController().signal }, {
    onMessage: (data) => messages.push(data),
    onStatus: (status, error) => {
      states.push(status)
      last = error
    },
  })
  await vi.runAllTimersAsync()
  await done
  vi.useRealTimers()
  expect(messages).toEqual(['1'])
  expect(states).toEqual(['connecting', 'open', 'reconnecting', 'reconnecting', 'failed'])
  expect(last?.message).toBe('No.')
})

test('the generated client fails like every other request', async () => {
  const answer = { type: 'validation_error', code: 'invalid_input', detail: 'Too long.', attr: 'name' }
  vi.stubGlobal('fetch', () => Promise.resolve(Response.json(answer, { status: 400 })))
  await expect(unwrap(api.GET('/_health'))).rejects.toMatchObject({ status: 400, code: 'invalid_input', attr: 'name' })
  vi.stubGlobal('fetch', () => Promise.reject(new TypeError('Failed to fetch')))
  await expect(unwrap(api.GET('/_health'))).rejects.toMatchObject({ status: 0, code: 'network' })
  vi.stubGlobal('fetch', () => Promise.resolve(Response.json({ version: '1', web_version: '2' })))
  const health = await unwrap(api.GET('/_health'))
  expect(health.version).toBe('1')
})
