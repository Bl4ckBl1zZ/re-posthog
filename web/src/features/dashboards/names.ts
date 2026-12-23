import type { QueryNode } from '@/api/query'

import type { Tile } from './api'

type Fields = Record<string, unknown>
const fields = (value: unknown): Fields => (typeof value === 'object' && value !== null ? (value as Fields) : {})
const text = (value: unknown): string | undefined => (typeof value === 'string' ? value : undefined)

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

/** The parts of an insight that filters of a dashboard replace and that change how it is drawn. */
const DRAWN: Record<string, { to: string; kinds: readonly string[] }> = {
  interval: { to: 'interval', kinds: ['TrendsQuery', 'FunnelsQuery', 'LifecycleQuery', 'StickinessQuery'] },
  compareFilter: { to: 'compareFilter', kinds: ['TrendsQuery', 'FunnelsQuery', 'StickinessQuery'] },
  breakdown_filter: { to: 'breakdownFilter', kinds: ['TrendsQuery', 'FunnelsQuery', 'RetentionQuery'] },
}

/** The query with what the server has replaced in it. Without it, weeks would be drawn as days. */
export function drawnQuery(query: QueryNode, filters: Record<string, unknown> | undefined): QueryNode {
  const source = innerQuery(query)
  const changed = Object.entries(DRAWN).flatMap(([from, { to, kinds }]) => {
    const value = filters?.[from]
    return value === undefined || value === null || !kinds.includes(source.kind) ? [] : [[to, value] as const]
  })
  if (changed.length === 0) return query
  const next: QueryNode = { ...source, ...Object.fromEntries(changed), kind: source.kind }
  return query === source ? next : { ...query, source: next }
}

/** What PostHog calls its widgets, and our page with the same things if there is one. */
const WIDGETS: Record<string, { name: string; page?: string }> = {
  activity_events_list: { name: 'Recent events', page: 'activity/explore' },
  session_replay_list: { name: 'Recent recordings', page: 'replay' },
  error_tracking_list: { name: 'Top issues', page: 'error_tracking' },
  experiments_list: { name: 'Experiments', page: 'experiments' },
  experiment_results: { name: 'Experiment results', page: 'experiments' },
  survey_results: { name: 'Survey results', page: 'surveys' },
  logs_list: { name: 'Recent logs' },
  metrics_table: { name: 'Metrics' },
  notebook_widget: { name: 'Notebook' },
  conversations_recent_tickets: { name: 'Recent tickets' },
  canvas_app: { name: 'Canvas app' },
}

export function widgetOf({ widget_type, name }: { widget_type: string; name: string }): { name: string; page?: string } {
  const known = Object.hasOwn(WIDGETS, widget_type) ? WIDGETS[widget_type] : undefined
  return { ...known, name: name || known?.name || 'Widget' }
}

export function tileName({ insight, text: words, button_tile, widget }: Pick<Tile, 'insight' | 'text' | 'button_tile' | 'widget'>): string {
  if (insight) return insightName(insight)
  if (button_tile) return `button ${button_tile.text}`
  if (widget) return widgetOf(widget).name
  return words?.body.slice(0, 40) ?? 'text'
}
