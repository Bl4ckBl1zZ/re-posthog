import type { TreeRow } from './tree'

export interface Bar {
  row: TreeRow
  /** Parts of the whole width, from 0 to 1. */
  left: number
  /** `null`: nobody has said how long it took. */
  width: number | null
}

export interface Timeline {
  bars: Bar[]
  /** Milliseconds from the first start to the last end. */
  length: number
  /** Milliseconds from the start, for the axis. */
  ticks: number[]
}

/** Round numbers that people can read: 1, 2 or 5 with zeros. */
export function ticksOf(length: number, most = 5): number[] {
  if (length <= 0) return [0]
  const raw = length / most
  const power = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 5, 10].map((times) => times * power).find((size) => length / size <= most) ?? length
  return Array.from({ length: Math.floor(length / step + 1e-9) + 1 }, (_, index) => index * step)
}

export function toTimeline(rows: readonly TreeRow[]): Timeline {
  const times = rows.map(({ event }) => {
    const start = Date.parse(event.started_at)
    return { start, end: start + (event.latency ?? 0) * 1000 }
  })
  const first = Math.min(...times.map(({ start }) => start))
  const length = Math.max(1, Math.max(...times.map(({ end }) => end)) - first)
  const bars = rows.map((row, index): Bar => {
    const { start, end } = times[index] ?? { start: first, end: first }
    return { row, left: (start - first) / length, width: row.event.latency === null ? null : (end - start) / length }
  })
  return { bars, length: rows.length === 0 ? 0 : length, ticks: rows.length === 0 ? [] : ticksOf(length) }
}
