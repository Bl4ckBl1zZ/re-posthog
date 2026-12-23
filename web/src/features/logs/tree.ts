import type { Span } from './api'

export interface TreeRow {
  span: Span
  depth: number
  /** Spans below it. */
  below: number
  /** Milliseconds after the start of the trace. */
  start: number
}

/**
 * Spans below their parents, the earliest first. A span whose parent is missing is at the top, and
 * so is one of a circle, which a broken SDK can send.
 */
export function toTree(spans: Span[]): { rows: TreeRow[]; duration: number } {
  const byId = new Map(spans.map((span) => [span.span_id, span]))
  const children = new Map<string, Span[]>()
  const tops: Span[] = []
  for (const span of spans) {
    if (span.parent_span_id !== span.span_id && byId.has(span.parent_span_id)) {
      children.set(span.parent_span_id, [...(children.get(span.parent_span_id) ?? []), span])
    } else tops.push(span)
  }
  const times = spans.map(({ timestamp }) => Date.parse(timestamp))
  const first = times.reduce((a, b) => Math.min(a, b), Infinity)
  const end = spans.reduce((latest, span, index) => Math.max(latest, times[index]! + span.duration_nano / 1e6), first)
  const rows: TreeRow[] = []
  const seen = new Set<Span>()
  const add = (top: Span) => {
    // Without recursion: traces can be thousands deep.
    const stack: { span: Span; depth: number }[] = [{ span: top, depth: 0 }]
    for (let next = stack.pop(); next; next = stack.pop()) {
      const { span, depth } = next
      if (seen.has(span)) continue
      seen.add(span)
      rows.push({ span, depth, below: 0, start: Date.parse(span.timestamp) - first })
      for (const child of (children.get(span.span_id) ?? []).toReversed()) stack.push({ span: child, depth: depth + 1 })
    }
  }
  tops.forEach(add)
  spans.forEach((span) => seen.has(span) || add(span))
  const path: number[] = []
  rows.forEach(({ depth }, index) => {
    path.length = depth
    for (const above of path) rows[above]!.below += 1
    path.push(index)
  })
  return { rows, duration: spans.length === 0 ? 0 : end - first }
}

/** Rows that are not below a closed one. */
export function visible(rows: TreeRow[], closed: ReadonlySet<string>): TreeRow[] {
  const shown: TreeRow[] = []
  for (let index = 0; index < rows.length; index++) {
    const row = rows[index]!
    shown.push(row)
    if (closed.has(row.span.uuid)) index += row.below
  }
  return shown
}
