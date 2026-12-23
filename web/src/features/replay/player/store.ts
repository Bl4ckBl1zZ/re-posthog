import type { Block } from '../api'
import { type Item, TYPE } from './events'

export interface Chunk {
  /** Of the first event of its first block. Null for the first and last chunk, in requests. */
  start: number
  end: number | null
  size: number
}

const CHUNK_SIZE = 512 * 1024

/** Groups blocks into requests. Each block starts in exactly one of them. */
export function planChunks(blocks: readonly Pick<Block, 'first_timestamp' | 'size'>[], size = CHUNK_SIZE): Chunk[] {
  const chunks: Chunk[] = []
  for (const block of blocks) {
    const start = Date.parse(block.first_timestamp)
    const last = chunks.at(-1)
    // Blocks that start together cannot be told apart by time.
    if (last && (last.size + block.size <= size || last.start === start)) last.size += block.size
    else {
      if (last) last.end = start
      chunks.push({ start, end: null, size: block.size })
    }
  }
  return chunks
}

/** What was loaded so far of one recording. */
export class RecordingStore {
  readonly #items: (Item[] | undefined)[]
  constructor(readonly chunks: readonly Chunk[]) {
    this.#items = chunks.map(() => undefined)
  }

  isLoaded = (index: number) => this.#items[index] !== undefined
  get isComplete() {
    return this.#items.every((items) => items !== undefined)
  }

  add(index: number, items: Item[]) {
    this.#items[index] = items.toSorted((a, b) => a.event.timestamp - b.event.timestamp)
  }

  /** The chunk with the blocks that start at this time or were the last to start before. */
  chunkAt(time: number): number {
    return Math.max(0, this.chunks.findLastIndex(({ start }) => start <= time))
  }

  /** All chunks around this one that are loaded without a gap, or null if it is not loaded itself. */
  runAt(index: number): { from: number; to: number } | null {
    if (!this.isLoaded(index)) return null
    let [from, to] = [index, index]
    while (from > 0 && this.isLoaded(from - 1)) from -= 1
    while (to + 1 < this.chunks.length && this.isLoaded(to + 1)) to += 1
    return { from, to }
  }

  /** Events in order. Blocks of two chunks can overlap. */
  items({ from, to }: { from: number; to: number }): Item[] {
    const all = this.#items.slice(from, to + 1).flatMap((items) => items ?? [])
    return all.sort((a, b) => a.event.timestamp - b.event.timestamp)
  }

  all(): Item[] {
    return this.items({ from: 0, to: this.chunks.length - 1 })
  }

  loadedParts(end: number): { start: number; end: number }[] {
    return this.chunks.flatMap((chunk, index) => (this.isLoaded(index) ? [{ start: chunk.start, end: chunk.end ?? end }] : []))
  }
}

/** The last full picture of the page up to a time, or else the first after it, with the size of the window. */
export function findSnapshot(items: readonly Item[], time: number): number {
  let index = items.findLastIndex(({ event }) => event.type === TYPE.Full && event.timestamp <= time)
  if (index < 0) index = items.findIndex(({ event }) => event.type === TYPE.Full)
  const before = index > 0 ? items[index - 1] : undefined
  return before?.event.type === TYPE.Meta ? index - 1 : index
}
