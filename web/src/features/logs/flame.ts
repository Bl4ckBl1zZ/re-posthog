import type { Span } from './api'
import { type CallRow, toCalls, toTree, type TreeRow } from './tree'

export interface Flame {
  calls: CallRow[]
  /** How many spans of the operation are in it, so that sums become averages. */
  samples: number
}

/** The calls below an operation, from several traces together. Its own calls inside of itself count below the first one. */
export function flameOf(traces: readonly Span[][], service: string, name: string): Flame {
  const all: TreeRow[] = []
  let samples = 0
  for (const spans of traces) {
    const { rows } = toTree(spans)
    for (let index = 0; index < rows.length; index++) {
      const { span, depth, below } = rows[index]!
      if (span.name !== name || span.service_name !== service) continue
      samples += 1
      all.push(...rows.slice(index, index + below + 1).map((row) => ({ ...row, depth: row.depth - depth })))
      index += below
    }
  }
  return { calls: toCalls(all), samples }
}

export interface FlameBox {
  call: CallRow
  /** Nanoseconds for one span of the operation. */
  average: number
  row: number
  /** Shares of the whole width. */
  left: number
  width: number
}

/** `focus` is the key of the call that takes the whole width. `whole` is what the width stands for, in nanoseconds. */
export function layFlame({ calls, samples }: Flame, focus: string | null, whole: number): FlameBox[] {
  const first = focus === null ? 0 : calls.findIndex(({ key }) => key === focus)
  const top = calls[first]
  if (!top || samples === 0) return []
  const shown = calls.slice(first, first + top.below + 1)
  /** What the calls inside take together, which is more than their parent if they run at the same time. */
  const inside = new Map<string, number>()
  const path: CallRow[] = []
  for (const call of shown) {
    path.length = call.depth - top.depth
    const above = path.at(-1)
    if (above) inside.set(above.key, (inside.get(above.key) ?? 0) + call.total)
    path.push(call)
  }
  const boxes: FlameBox[] = []
  const open: { box: FlameBox; next: number }[] = []
  for (const call of shown) {
    const row = call.depth - top.depth
    open.length = row
    const above = open.at(-1)
    const average = call.total / samples
    const box: FlameBox = above
      ? { call, average, row, left: above.next, width: (above.box.width * call.total) / Math.max(1, above.box.call.total, inside.get(above.box.call.key) ?? 0) }
      : { call, average, row, left: 0, width: Math.min(1, average / Math.max(1, whole)) }
    if (above) above.next += box.width
    boxes.push(box)
    open.push({ box, next: box.left })
  }
  return boxes
}

/** Those with a usual duration, since a single slow one says little about a time. */
export function typicalOf<One extends { trace_id: string; duration_nano: number }>(spans: readonly One[], count: number): One[] {
  const sorted = spans.toSorted((a, b) => a.duration_nano - b.duration_nano)
  const middle = sorted[Math.floor((sorted.length - 1) / 2)]?.duration_nano ?? 0
  const near = sorted.sort((a, b) => Math.abs(a.duration_nano - middle) - Math.abs(b.duration_nano - middle))
  return [...new Map(near.toReversed().map((one) => [one.trace_id, one])).values()].toReversed().slice(0, count)
}
