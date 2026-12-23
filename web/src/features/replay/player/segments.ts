import { fieldsOf, type Item, SOURCE, TYPE } from './events'

/** A part of the recording in which one window is shown. */
export interface Segment {
  windowId: string
  /** Milliseconds, up to but not with `end`. */
  start: number
  end: number
  /** Somebody used the page. */
  isActive: boolean
}

/** Shorter breaks between two actions still count as use. */
export const BREAK = 5000
const USE = new Set<number>([
  SOURCE.MouseMove,
  SOURCE.MouseInteraction,
  SOURCE.Scroll,
  SOURCE.Resize,
  SOURCE.Input,
  SOURCE.TouchMove,
  SOURCE.Media,
  SOURCE.Drag,
])

const isUse = ({ event }: Item) => event.type === TYPE.Incremental && USE.has(Number(fieldsOf(event.data).source))

/** Splits `start` to `end` by window and by use. `items` are in order. */
export function toSegments(items: readonly Item[], start: number, end: number): Segment[] {
  if (end <= start) return []
  const runs: Segment[] = []
  for (const item of items) {
    const time = item.event.timestamp
    if (!isUse(item) || time < start || time >= end) continue
    const last = runs.at(-1)
    if (last?.windowId === item.windowId && time - last.end <= BREAK) last.end = Math.max(last.end, time + 1)
    else {
      // Two windows at once: the last one that was used is shown.
      if (last && last.end > time) last.end = time
      runs.push({ windowId: item.windowId, start: time, end: time + 1, isActive: true })
    }
  }
  const [first] = runs
  if (!first) {
    // Without any use there is nothing to skip to, so all of it is shown.
    const only = items.find(({ event }) => event.type === TYPE.Full) ?? items[0]
    return only ? [{ windowId: only.windowId, start, end, isActive: true }] : []
  }
  const segments: Segment[] = []
  let at = start
  for (const run of runs) {
    if (run.end <= run.start) continue
    const before = segments.at(-1)
    if (run.start > at) {
      // A short break belongs to what was there before.
      if (before && run.start - at <= BREAK) before.end = run.start
      else segments.push({ windowId: before?.windowId ?? run.windowId, start: at, end: run.start, isActive: false })
    }
    segments.push(run)
    at = run.end
  }
  if (at < end) {
    const last = segments.at(-1)
    if (last && end - at <= BREAK) last.end = end
    else segments.push({ windowId: last?.windowId ?? first.windowId, start: at, end, isActive: false })
  }
  return segments
}

/** The one at a time. In order, so half of them can be left out at each step. */
export function segmentAt(segments: readonly Segment[], time: number): Segment | undefined {
  let low = 0
  let high = segments.length
  while (low < high) {
    const middle = (low + high) >> 1
    if ((segments[middle]?.end ?? 0) <= time) low = middle + 1
    else high = middle
  }
  const found = segments[low]
  return found && found.start <= time ? found : undefined
}
