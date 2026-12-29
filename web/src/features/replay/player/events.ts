import type { eventWithTime } from '@rrweb/types'

import { toDom } from './mobile'
import { joinStyles } from './styles'

/** The numbers of rrweb, without loading it. */
export const TYPE = { Full: 2, Incremental: 3, Meta: 4, Custom: 5, Plugin: 6 } as const
export const SOURCE = {
  Mutation: 0,
  MouseMove: 1,
  MouseInteraction: 2,
  Scroll: 3,
  Resize: 4,
  Input: 5,
  TouchMove: 6,
  Media: 7,
  StyleSheetRule: 8,
  Canvas: 9,
  Font: 10,
  Drag: 12,
} as const

/** An event as it was recorded. What is in `data` depends on the type, and comes from other people's pages. */
export interface RawEvent {
  type: number
  timestamp: number
  data: unknown
}

export interface Item {
  windowId: string
  event: RawEvent
}

export type Fields = Record<string, unknown>
export const fieldsOf = (value: unknown): Fields => (typeof value === 'object' && value !== null ? (value as Fields) : {})

/** Bytes that all the compressed parts of a recording may still take: a small upload must not fill the memory of the browser. */
export interface Room {
  left: number
}
export const newRoom = (): Room => ({ left: 512 * 1024 * 1024 })

/** posthog-js puts gzip or zstd into a text, one byte per character. */
async function expand(text: string, room: Room): Promise<unknown> {
  const bytes = Uint8Array.from(text, (character) => character.charCodeAt(0))
  const format = bytes[0] === 0x1f && bytes[1] === 0x8b ? 'gzip' : 'zstd'
  const reader = new Blob([bytes]).stream().pipeThrough(new DecompressionStream(format as CompressionFormat)).getReader()
  const decoder = new TextDecoder()
  let json = ''
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    room.left -= value.byteLength
    if (room.left < 0) {
      void reader.cancel()
      throw new Error('This recording is too large.')
    }
    json += decoder.decode(value, { stream: true })
  }
  return JSON.parse(json + decoder.decode())
}

async function decode(event: RawEvent & { cv?: unknown }, room: Room): Promise<RawEvent> {
  if (event.cv === undefined) return event
  if (event.type === TYPE.Full && typeof event.data === 'string') return { ...event, data: await expand(event.data, room) }
  const data = { ...fieldsOf(event.data) }
  if (event.type !== TYPE.Incremental) return event
  for (const key of ['adds', 'removes', 'texts', 'attributes']) {
    if (typeof data[key] === 'string') data[key] = data[key] === '' ? [] : await expand(data[key], room)
  }
  return { ...event, data }
}

/**
 * A recorded page can ask browsers to tell other servers which address loads its pictures. Here that is
 * the address of the recording, and for a shared one its secret. `srcdoc` is a page of its own.
 *
 * `crossorigin` asks a server whether the site of the recorded page may read a file. Here it would ask
 * for our site, and get no picture. `integrity` needs that answer. To show a file, neither is needed.
 */
const DROPPED = new Set(['referrerpolicy', 'srcdoc', 'crossorigin', 'integrity'])
function cleanPage(value: unknown) {
  if (Array.isArray(value)) return value.forEach(cleanPage)
  if (typeof value !== 'object' || value === null) return
  const fields = value as Fields
  for (const [key, inner] of Object.entries(fields)) {
    const name = key.toLowerCase()
    const isReferrer = name === 'name' && typeof inner === 'string' && inner.trim().toLowerCase() === 'referrer'
    if (DROPPED.has(name) || isReferrer) delete fields[key]
    else cleanPage(inner)
  }
}

const pause = () => new Promise((resolve) => setTimeout(resolve))

/** Reads the lines of the server. `room` is shared by all parts of a recording. The page stays usable while it does. */
export async function readSnapshots(lines: string, room = newRoom()): Promise<{ items: Item[]; damaged: number }> {
  const items: Item[] = []
  let damaged = 0
  let since = performance.now()
  for (let start = 0; start < lines.length; ) {
    const found = lines.indexOf('\n', start)
    const end = found < 0 ? lines.length : found
    const line = lines.slice(start, end)
    start = end + 1
    if (line === '') continue
    try {
      const [windowId, event] = JSON.parse(line) as [string, RawEvent]
      if (typeof event.timestamp !== 'number') throw new Error('No time.')
      const readable = toDom(await decode(event, room))
      if (readable.type === TYPE.Full || readable.type === TYPE.Incremental) {
        cleanPage(readable.data)
        joinStyles(readable.data)
      }
      items.push({ windowId, event: readable })
    } catch {
      damaged += 1
    }
    if (performance.now() - since > 30) {
      await pause()
      since = performance.now()
    }
  }
  return { items, damaged }
}

/** For rrweb, which checks nothing itself. */
export const forReplayer = (events: RawEvent[]) => events as unknown as eventWithTime[]
