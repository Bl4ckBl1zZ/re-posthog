import type { QueryNode } from '@/api/query'

export type Fields = Record<string, unknown>
export const fields = (value: unknown): Fields => (typeof value === 'object' && value !== null ? (value as Fields) : {})
export const text = (value: unknown): string | undefined => (typeof value === 'string' ? value : undefined)

/** The query without the nodes that only say how to show it. */
export function innerQuery(query: QueryNode): QueryNode {
  let node = query
  for (let depth = 0; depth < 5 && typeof fields(node.source).kind === 'string'; depth++) node = node.source as QueryNode
  return node
}

const KINDS: Record<string, string> = {
  TrendsQuery: 'Trends',
  FunnelsQuery: 'Funnel',
  RetentionQuery: 'Retention',
  PathsQuery: 'Paths',
  StickinessQuery: 'Stickiness',
  LifecycleQuery: 'Lifecycle',
  HogQLQuery: 'SQL',
  EventsQuery: 'Events',
}
export const kindOf = (query: QueryNode) => KINDS[innerQuery(query).kind] ?? 'Insight'

/** The name of an insight, or what it counts. */
export function insightName({ name, query }: { name: string; query: QueryNode }): string {
  if (name !== '') return name
  const { series } = innerQuery(query)
  const names = (Array.isArray(series) ? series : []).map((item) => {
    const { custom_name, name: own, event } = fields(item)
    return text(custom_name) ?? text(own) ?? text(event)
  })
  const known = names.filter((item) => item !== undefined)
  return known.length > 0 ? `${kindOf(query)}: ${known.slice(0, 3).join(', ')}` : `Untitled ${kindOf(query).toLowerCase()}`
}
