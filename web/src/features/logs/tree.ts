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
export function unfolded<Row extends { below: number }>(rows: readonly Row[], keyOf: (row: Row) => string, closed: ReadonlySet<string>): Row[] {
  const shown: Row[] = []
  for (let index = 0; index < rows.length; index++) {
    const row = rows[index]!
    shown.push(row)
    if (closed.has(keyOf(row))) index += row.below
  }
  return shown
}
export const visible = (rows: readonly TreeRow[], closed: ReadonlySet<string>) => unfolded(rows, ({ span }) => span.uuid, closed)

/** Calls of the same operation below the same one, added up. */
export interface CallRow {
  key: string
  name: string
  service: string
  depth: number
  below: number
  count: number
  errors: number
  /** Nanoseconds of all of them. */
  total: number
  self: number
  /** Every span in it, the first one opens. */
  spans: Span[]
}

const operationOf = ({ service_name, name }: Span) => `${service_name}\n${name}`
/** Servers give the time without the children. Without it, all of it counts. */
const selfOf = ({ self_time_nano, duration_nano }: Span) => self_time_nano ?? duration_nano

/** The tree of `toTree` with equal calls as one row, those with the most time first. */
export function toCalls(rows: readonly TreeRow[]): CallRow[] {
  interface Node extends CallRow {
    children: Map<string, Node>
  }
  const top = new Map<string, Node>()
  const path: Node[] = []
  for (const { span, depth } of rows) {
    path.length = Math.min(path.length, depth)
    const above = path.at(-1)
    const siblings = above?.children ?? top
    const operation = operationOf(span)
    let node = siblings.get(operation)
    if (!node) {
      const key = `${above?.key ?? ''}/${operation}`
      node = { key, name: span.name, service: span.service_name, depth: path.length, below: 0, count: 0, errors: 0, total: 0, self: 0, spans: [], children: new Map() }
      siblings.set(operation, node)
    }
    node.count += 1
    node.errors += span.status_code === 2 ? 1 : 0
    node.total += span.duration_nano
    node.self += selfOf(span)
    node.spans.push(span)
    path.push(node)
  }
  const result: CallRow[] = []
  const slowest = (nodes: Map<string, Node>) => [...nodes.values()].sort((a, b) => a.total - b.total)
  // Without recursion, as in `toTree`.
  const stack = slowest(top)
  for (let node = stack.pop(); node; node = stack.pop()) {
    const { children, ...row } = node
    result.push(row)
    stack.push(...slowest(children))
  }
  const above: CallRow[] = []
  for (const row of result) {
    above.length = row.depth
    for (const one of above) one.below += 1
    above.push(row)
  }
  return result
}

export interface OperationTotal {
  key: string
  name: string
  service: string
  count: number
  self: number
  first: Span
}

/** Where the time went: by the time without that of the calls inside, the most first. */
export function toOperations(spans: readonly Span[]): OperationTotal[] {
  const totals = new Map<string, OperationTotal>()
  for (const span of spans) {
    const key = operationOf(span)
    const total = totals.get(key) ?? { key, name: span.name, service: span.service_name, count: 0, self: 0, first: span }
    total.count += 1
    total.self += selfOf(span)
    totals.set(key, total)
  }
  return [...totals.values()].sort((a, b) => b.self - a.self)
}
