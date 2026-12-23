import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { followStream, type StreamStatus } from './event-stream'

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

function follow(answer: (call: number) => Response) {
  const calls: number[] = []
  const signals: AbortSignal[] = []
  const status: StreamStatus[] = []
  vi.stubGlobal('fetch', (request: Request) => {
    calls.push(Date.now())
    signals.push(request.signal)
    return Promise.resolve(answer(calls.length))
  })
  const controller = new AbortController()
  const start = Date.now()
  void followStream('/x/', { signal: controller.signal }, { onMessage: () => undefined, onStatus: (next) => status.push(next) })
  return { status, signals, stop: () => controller.abort(), at: () => calls.map((time) => time - start) }
}

test('waits longer each time, and up to a limit', async () => {
  const stream = follow(() => new Response('', { status: 503 }))
  await vi.advanceTimersByTimeAsync(120_000)
  stream.stop()
  const gaps = stream.at().slice(1).map((time, index) => time - (stream.at()[index] ?? 0))
  expect(gaps.slice(0, 5)).toEqual([1000, 2000, 4000, 8000, 15_000])
  expect(Math.max(...gaps)).toBe(15_000)
})

test('goes on after a 429, and waits as long as the server asks', async () => {
  const stream = follow((call) =>
    call === 1 ? new Response('{}', { status: 429, headers: { 'Retry-After': '30' } }) : new Response('{}', { status: 429 }),
  )
  await vi.advanceTimersByTimeAsync(29_000)
  expect(stream.at()).toEqual([0])
  await vi.advanceTimersByTimeAsync(2000)
  expect(stream.at()).toEqual([0, 30_000])
  expect(stream.status).not.toContain('failed')
  stream.stop()
})

test.each([400, 403, 404])('stops after a %i', async (code) => {
  const stream = follow(() => new Response('{}', { status: code }))
  await vi.advanceTimersByTimeAsync(60_000)
  expect(stream.at()).toEqual([0])
  expect(stream.status.at(-1)).toBe('failed')
})

test('a stream that says nothing for a minute is opened again', async () => {
  const stream = follow(() => new Response(new ReadableStream({ start: () => undefined })))
  await vi.advanceTimersByTimeAsync(50_000)
  expect(stream.at()).toHaveLength(1)
  await vi.advanceTimersByTimeAsync(20_000)
  expect(stream.at().length).toBeGreaterThan(1)
  stream.stop()
})

test('stops when it is told to', async () => {
  const stream = follow(() => new Response('', { status: 503 }))
  await vi.advanceTimersByTimeAsync(1500)
  stream.stop()
  const before = stream.at().length
  await vi.advanceTimersByTimeAsync(60_000)
  expect(stream.at()).toHaveLength(before)
})

test('a server that never answers is asked again', async () => {
  const calls: Request[] = []
  vi.stubGlobal('fetch', (request: Request) => {
    calls.push(request)
    return new Promise((_, reject) => {
      request.signal.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError')))
    })
  })
  const controller = new AbortController()
  void followStream('/x/', { signal: controller.signal }, { onMessage: () => undefined, onStatus: () => undefined })
  await vi.advanceTimersByTimeAsync(70_000)
  controller.abort()
  expect(calls.length).toBeGreaterThan(1)
})
