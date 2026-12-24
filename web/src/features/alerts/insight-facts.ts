import { type SeriesNode, seriesLetter } from '@/components/series/series'
import { eventLabel } from '@/lib/labels'
import { plainText } from '@/lib/plain-text'

import type { Source } from './api'

export type InsightKind = 'TrendsQuery' | 'HogQLQuery' | 'FunnelsQuery'
type Fields = Record<string, unknown>
type Query = Source['query']

const fields = (value: unknown): Fields => (typeof value === 'object' && value !== null ? (value as Fields) : {})
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])

/** The query itself, without the nodes around it that say how to show it. */
export function innerQuery(query: Query): Fields {
  let node = fields(query)
  while (typeof node.source === 'object' && node.source !== null) node = fields(node.source)
  return node
}

const vizTypeOf = (query: Fields) => fields(query.funnelsFilter).funnelVizType

/** The kind of what an alert can watch, or `null` if there is no value in it to watch. */
export function kindOf(query: Query): InsightKind | null {
  const inner = innerQuery(query)
  const { kind } = inner
  if (kind === 'FunnelsQuery' && vizTypeOf(inner) === 'time_to_convert') return null
  return kind === 'TrendsQuery' || kind === 'HogQLQuery' || kind === 'FunnelsQuery' ? kind : null
}

export function whyNoAlerts(query: Query): string {
  return innerQuery(query).kind === 'FunnelsQuery'
    ? 'A funnel that shows the time to convert has no value that an alert could watch.'
    : 'Alerts work with trends, funnels and SQL insights.'
}

/** Trends that show one number for the whole time. As on the server. */
const TOTALS = [
  'BoldNumber',
  'ActionsPie',
  'ActionsDonut',
  'ActionsProportionBar',
  'ActionsBarValue',
  'ActionsTable',
  'WorldMap',
  'CalendarHeatmap',
]

/** What the form has to know about the insight. */
export interface InsightFacts {
  kind: InsightKind | null
  /** Its values are one after the other in time, so they can be compared with those before. */
  isOverTime: boolean
  hasBreakdown: boolean
  /** The length of its periods, such as `day`. */
  interval: string
  /** The insight itself shows no period that is still going on. */
  leavesOutCurrent: boolean
  /** The lines that can be watched, by their position. */
  series: { value: string; label: string }[]
  /** Names of the steps of a funnel. */
  steps: string[]
}

/** The name that somebody gave it, or that of its events as people read them. */
function nameOf(node: SeriesNode): string {
  if (node.custom_name) return node.custom_name
  if (node.kind === 'EventsNode') return node.event === null ? 'All events' : eventLabel(node.event)
  if (node.kind === 'GroupNode' && node.nodes?.length) return node.nodes.map(nameOf).join(', ')
  return node.name ?? 'Untitled'
}

export function factsOf(query: Query): InsightFacts {
  const inner = innerQuery(query)
  const kind = kindOf(query)
  const nodes = list(inner.series) as SeriesNode[]
  const filter = fields(inner.trendsFilter)
  const display = typeof filter.display === 'string' ? filter.display : ''
  const formulas = [
    ...list(filter.formulaNodes).map((node) => ({ formula: plainText(fields(node).formula), name: fields(node).custom_name })),
    ...list(filter.formulas).map((formula) => ({ formula: String(formula), name: undefined })),
    ...(typeof filter.formula === 'string' && filter.formula !== '' ? [{ formula: filter.formula, name: undefined }] : []),
  ]
  // A calendar shows the first series, whatever the formulas say.
  const lines =
    formulas.length > 0 && display !== 'CalendarHeatmap'
      ? formulas.map(({ formula, name }) => `${typeof name === 'string' && name !== '' ? name : 'Formula'} (${formula})`)
      : nodes.slice(0, display === 'CalendarHeatmap' ? 1 : undefined).map((node, index) => `${seriesLetter(index)} - ${nameOf(node)}`)
  const breakdown = fields(inner.breakdownFilter)
  const single = breakdown.breakdown
  return {
    kind,
    isOverTime:
      kind === 'TrendsQuery' ? !TOTALS.includes(display) : kind === 'FunnelsQuery' ? vizTypeOf(inner) === 'trends' : false,
    hasBreakdown: (Array.isArray(single) ? single.length > 0 : Boolean(single)) || list(breakdown.breakdowns).length > 0,
    interval: typeof inner.interval === 'string' && inner.interval !== '' ? inner.interval : 'day',
    leavesOutCurrent: fields(inner.dateRange).excludeIncompletePeriods === true,
    series: kind === 'TrendsQuery' ? lines.map((label, index) => ({ value: String(index), label })) : [],
    steps: kind === 'FunnelsQuery' ? nodes.map(nameOf) : [],
  }
}

/** The whole funnel, from the first step to the last. */
export const OVERALL = 'overall'

interface StepChoice {
  value: string
  label: string
  group: string
}

/** What of a funnel can be watched: from one step to the next, and from the first to a later one. */
export function stepChoices(steps: readonly string[]): StepChoice[] {
  const last = steps.length - 1
  if (last < 1) return []
  const all = { value: OVERALL, label: `${steps[0]} → ${steps[last]}`, group: 'From entry' }
  if (last === 1) return [{ ...all, group: '' }]
  return [
    ...steps.slice(1).map((step, index) => ({ value: `prev:${index + 1}`, label: `${steps[index]} → ${step}`, group: 'Step-over-step' })),
    ...steps.slice(2, last).map((step, index) => ({ value: `start:${index + 2}`, label: `${steps[0]} → ${step}`, group: 'From entry' })),
    all,
  ]
}

/** The choice that a stored setting means, of which some mean the same. */
export function toStepChoice(config: Fields | null | undefined, count: number): string {
  const last = count - 1
  const step = typeof config?.funnel_step === 'number' ? config.funnel_step : last
  if (count <= 2) return OVERALL
  if (config?.metric === 'conversion_from_previous') return step <= 0 ? OVERALL : `prev:${step}`
  if (step >= last) return OVERALL
  return step <= 1 ? 'prev:1' : `start:${step}`
}

export function fromStepChoice(choice: string): { metric: string; funnel_step: number | null } {
  const [kind, step] = choice.split(':')
  if (step === undefined) return { metric: 'conversion_from_start', funnel_step: null }
  return { metric: kind === 'prev' ? 'conversion_from_previous' : 'conversion_from_start', funnel_step: Number(step) }
}
