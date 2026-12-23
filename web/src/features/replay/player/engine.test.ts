import { gzipSync } from 'node:zlib'
import { describe, expect, test } from 'vitest'

import { resolveDate } from '../filters'
import { PlayerController, type Screen } from './controller'
import { fieldsOf, type Item, type RawEvent, readSnapshots } from './events'
import { consoleLines, networkRequests } from './logs'
import { toSegments } from './segments'
import { planChunks } from './store'

const full = (timestamp: number, windowId = 'a'): Item => ({ windowId, event: { type: 2, timestamp, data: {} } })
const move = (timestamp: number, windowId = 'a'): Item => ({ windowId, event: { type: 3, timestamp, data: { source: 1 } } })
const change = (timestamp: number, windowId = 'a'): Item => ({ windowId, event: { type: 3, timestamp, data: { source: 0 } } })
const iso = (time: number) => new Date(time).toISOString()

describe('reading', () => {
  const latin = (value: unknown) => gzipSync(JSON.stringify(value)).toString('latin1')

  test('expands what the SDK has compressed, and leaves out what is damaged', async () => {
    const lines = [
      ['a', { type: 2, timestamp: 1, cv: '2024-10', data: latin({ node: { id: 'é' } }) }],
      ['a', { type: 3, timestamp: 2, cv: '2024-10', data: { source: 0, adds: latin([1]), removes: '', texts: latin([]), attributes: latin([2]) } }],
      ['b', { type: 2, timestamp: 3, cv: '2024-10', data: 'broken' }],
      ['b', { type: 4, timestamp: 4, data: { width: 1 } }],
    ]
    const { items, damaged } = await readSnapshots(`${lines.map((line) => JSON.stringify(line)).join('\n')}\n{"half`)
    expect(damaged).toBe(2)
    expect(items.map(({ windowId, event }) => [windowId, event.data])).toEqual([
      ['a', { node: { id: 'é' } }],
      ['a', { source: 0, adds: [1], removes: [], texts: [], attributes: [2] }],
      ['b', { width: 1 }],
    ])
  })

  test('mobile screens become pages', async () => {
    const box = { id: 101, type: 'div', x: 1, y: 2, width: 30, height: 40, style: { color: 'red;x:y' }, childWireframes: [{ id: 102, type: 'text', text: 'Hi', width: 9, height: 9 }] }
    const lines = [
      ['a', { type: 2, timestamp: 1, data: { wireframes: [box] } }],
      ['a', { type: 3, timestamp: 2, data: { source: 0, updates: [{ parentId: 101, wireframe: { id: 102, type: 'text', text: 'Bye', width: 9, height: 9 } }] } }],
    ]
    const { items } = await readSnapshots(lines.map((line) => JSON.stringify(line)).join('\n'))
    const page = JSON.stringify(items[0]?.event.data)
    expect(page).toContain('"textContent":"Hi"')
    expect(page).toContain('left:1px;top:2px;width:30px;height:40px')
    expect(page).not.toContain('x:y')
    const { adds, removes } = fieldsOf(items[1]?.event.data)
    expect(removes).toEqual([{ parentId: 101, id: 102 }])
    expect(adds).toMatchObject([{ parentId: 101, node: { id: 102 } }, { parentId: 102, node: { textContent: 'Bye' } }])
  })
})

test('segments follow the window that is used', () => {
  const items = [full(0), move(1000), move(4000), change(9000), move(30_000, 'b'), move(31_000, 'b')]
  expect(toSegments(items, 0, 40_000)).toEqual([
    { windowId: 'a', start: 0, end: 1000, isActive: false },
    { windowId: 'a', start: 1000, end: 4001, isActive: true },
    { windowId: 'a', start: 4001, end: 30_000, isActive: false },
    { windowId: 'b', start: 30_000, end: 31_001, isActive: true },
    { windowId: 'b', start: 31_001, end: 40_000, isActive: false },
  ])
  // Without any use, nothing is skipped.
  expect(toSegments([full(0), change(50_000)], 0, 60_000)).toEqual([{ windowId: 'a', start: 0, end: 60_000, isActive: true }])
})

test('blocks that start together are loaded together', () => {
  const blocks = [1, 1, 5, 9].map((time) => ({ first_timestamp: iso(time), size: 60 }))
  expect(planChunks(blocks, 100)).toEqual([
    { start: 1, end: 5, size: 120 },
    { start: 5, end: 9, size: 60 },
    { start: 9, end: null, size: 60 },
  ])
})

test('console and network', () => {
  const plugin = (name: string, payload: unknown): Item => ({ windowId: 'a', event: { type: 6, timestamp: 7, data: { plugin: name, payload } } })
  const items = [
    plugin('rrweb/console@1', { level: 'error', payload: ['"Failed"', '{"a":1}'], trace: ['at x'] }),
    plugin('rrweb/network@1', { requests: [
      { name: 'https://example.com/a', method: 'post', status: 500, duration: 3.5, entryType: 'resource', responseBody: 'no' },
      { name: 'first-paint', entryType: 'paint' },
    ] }),
  ]
  expect(consoleLines(items)).toMatchObject([{ level: 'error', text: 'Failed {"a":1}', time: 7 }])
  expect(networkRequests(items)).toMatchObject([{ method: 'POST', status: 500, details: { responseBody: 'no' } }])
})

test('dates of the picker are times in the zone of the project', () => {
  const now = Date.parse('2026-12-22T23:30:00Z')
  const resolve = (value: string, end = false) => resolveDate(value, 'Europe/Berlin', end, now)
  expect(resolve('all')).toBeNull()
  expect(resolve('-1h')).toBe('2026-12-22T22:30:00.000Z')
  // It is the 23rd in Berlin already.
  expect(resolve('dStart')).toBe('2026-12-22T23:00:00.000Z')
  expect(resolve('-1dEnd')).toBe('2026-12-22T23:00:00.000Z')
  expect(resolve('mStart')).toBe('2026-11-30T23:00:00.000Z')
  expect(resolve('2026-07-01')).toBe('2026-06-30T22:00:00.000Z')
  expect(resolve('2026-07-01', true)).toBe('2026-07-01T22:00:00.000Z')
})

describe('playing', () => {
  /** Ten chunks of ten seconds, a full picture at the start of the first, and one after 50 s. */
  function setUp(items: Item[], size = 1) {
    const chunks = planChunks(Array.from({ length: 10 }, (_, n) => ({ first_timestamp: iso(n * 10_000), size })), size)
    const log: string[] = []
    const loads: number[] = []
    let fails = false
    const player = new PlayerController({
      chunks,
      start: 0,
      end: 100_000,
      load: ({ start, end }) => {
        loads.push((start ?? 0) / 10_000)
        if (fails) return Promise.reject(new Error('Offline'))
        const own = items.filter(({ event }) => event.timestamp >= (start ?? 0) && event.timestamp < (end ?? Infinity))
        return Promise.resolve({ items: own, damaged: 0 })
      },
      createScreen: (events: RawEvent[]): Screen => {
        let time = 0
        log.push(`new ${events[0]?.timestamp}`)
        return {
          play: (offset) => void (log.push(`play ${offset}`), (time = offset)),
          pause: (offset) => void (offset !== undefined && log.push(`pause ${offset}`)),
          setSpeed: () => undefined,
          add: (event) => void log.push(`add ${event.timestamp}`),
          time: () => time,
          destroy: () => void log.push('destroy'),
        }
      },
    })
    return { player, log, loads, fail: (value: boolean) => (fails = value) }
  }
  const settle = () => new Promise((resolve) => setTimeout(resolve, 5))
  const BIG = 5 * 1024 * 1024

  test('goes back to the last full picture, and no further', async () => {
    const { player, log, loads } = setUp([full(0), full(50_000), move(71_000), move(75_000)], BIG)
    player.open(72_000)
    expect(player.getState().isWaiting).toBe(true)
    await settle()
    expect(loads).toEqual([7, 6, 5, 8, 9])
    expect(log.slice(0, 2)).toEqual(['new 50000', 'pause 22000'])
    expect(player.getState()).toMatchObject({ isWaiting: false, isComplete: false, time: 72_000 })
  })

  test('skips what nobody used, and ends', async () => {
    const { player, log } = setUp([full(0), move(500), move(80_000), move(99_000)])
    player.open()
    player.play()
    await settle()
    player.tick(600)
    expect(player.getState().time).toBe(79_500)
    expect(log.at(-1)).toBe('play 79500')
    for (let n = 0; n < 40; n++) player.tick(1000)
    expect(player.getState()).toMatchObject({ isEnded: true, isPlaying: false, time: 100_000 })
    // Past the last event, or its change would be missing.
    expect(log.at(-1)).toBe('pause 100001')
    player.play()
    expect(player.getState()).toMatchObject({ isEnded: false, isPlaying: true, time: 0 })
  })

  test('shows what someone went to, even if nobody used it', async () => {
    const { player } = setUp([full(0), move(500), move(80_000)])
    player.open()
    player.play()
    await settle()
    player.seek(30_000)
    player.tick(1000)
    expect(player.getState().time).toBe(31_000)
    for (let n = 0; n < 5; n++) player.tick(1000)
    expect(player.getState().time).toBeGreaterThan(79_000)
  })

  test('changes the window', async () => {
    const { player, log } = setUp([full(0), full(100, 'b'), move(200), move(1000, 'b')])
    player.open()
    player.play()
    await settle()
    player.tick(300)
    player.tick(1000)
    expect(log.filter((line) => line.startsWith('new'))).toEqual(['new 0', 'new 100'])
  })

  test('a fault can be tried again', async () => {
    const { player, fail } = setUp([full(0), move(100)])
    fail(true)
    player.open()
    await settle()
    expect(player.getState().error?.message).toBe('Offline')
    fail(false)
    player.retry()
    await settle()
    expect(player.getState()).toMatchObject({ error: null, isComplete: true, isWaiting: false })
  })
})
