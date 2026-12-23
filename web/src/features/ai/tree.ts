import type { TraceEvent } from './api'

export interface TreeRow {
  event: TraceEvent
  depth: number
}

/**
 * The spans of a trace, each below its parent and in the order of time. Events whose parent is
 * missing, and those in a circle of wrong ids, stand at the top, so that nothing is hidden.
 */
export function toTree(events: readonly TraceEvent[]): TreeRow[] {
  const spans = events.filter(({ event }) => event !== '$ai_trace' && event !== '$ai_feedback' && event !== '$ai_metric')
  const ids = new Set(spans.map(({ span_id }) => span_id).filter((id) => id !== ''))
  const children = new Map<string, TraceEvent[]>()
  const top: TraceEvent[] = []
  for (const event of spans) {
    const { parent_id: parent, span_id: own } = event
    if (parent === '' || parent === own || !ids.has(parent)) top.push(event)
    else children.set(parent, [...(children.get(parent) ?? []), event])
  }
  const rows: TreeRow[] = []
  const seen = new Set<string>()
  const add = (first: TraceEvent) => {
    const open: TreeRow[] = [{ event: first, depth: 0 }]
    for (let row = open.pop(); row; row = open.pop()) {
      if (seen.has(row.event.uuid)) continue
      seen.add(row.event.uuid)
      rows.push(row)
      const depth = row.depth + 1
      const below = row.event.span_id === '' ? [] : (children.get(row.event.span_id) ?? [])
      open.push(...below.toReversed().map((event) => ({ event, depth })))
    }
  }
  top.forEach(add)
  spans.forEach((event) => {
    if (!seen.has(event.uuid)) add(event)
  })
  return rows
}
