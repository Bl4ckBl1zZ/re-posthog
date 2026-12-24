import type { QueryNode } from '@/api/query'
import type {
  BreakdownValue,
  FunnelPoint,
  FunnelTrendPoint,
  LifecycleResult,
  PathsPoint,
  RetentionPoint,
  RetentionResult,
  StickinessPoint,
  TrendPoint,
} from '@/charts'

import { seriesName } from '@/components/series/series'

import { defaultQuery, formulasOf, type InsightQuery, optionalSteps, runnable } from './query'

/** The persons, or groups, behind one value of a chart. */
export interface Actors {
  title: string
  /** `source` of an `ActorsQuery`. */
  source: QueryNode
  /** Other values of the same chart to go to, by their key in `source`. The server knows those of trends. */
  choices?: ActorChoice[] | undefined
  /** Of retention: the periods and how many came back in each, for a mark at each one in which somebody did. */
  periods?: { label: string; count: number }[] | undefined
  /** The period that was clicked. */
  period?: number | undefined
}

export interface ActorChoice {
  key: 'day' | 'status' | 'funnelStep'
  label: string
  options: { label: string; value: string | number }[]
}

const drop = (value: Record<string, unknown>) =>
  Object.fromEntries(Object.entries(value).filter(([, item]) => item !== undefined && item !== null))

/** The query that gave the chart: without filters that are not finished. */
const clean = (query: InsightQuery): InsightQuery => runnable(query) ?? query

const insightActors = (source: InsightQuery, where: Record<string, unknown>): QueryNode => ({
  kind: 'InsightActorsQuery',
  source: clean(source),
  ...drop(where),
})

const text = (value: BreakdownValue | undefined): string =>
  value === undefined || value === null || value === '' ? '' : Array.isArray(value) ? value.join(' · ') : String(value)
const title = (...parts: (string | null | undefined)[]) => parts.filter(Boolean).join(' · ')

/** Numbers and texts stay as they are, since the server compares them with the values of events. */
const breakdown = (value: BreakdownValue | undefined) =>
  value === undefined || value === null ? undefined : Array.isArray(value) ? value.map((item) => String(item ?? '')) : value

const isCompared = ({ compareFilter }: InsightQuery) => compareFilter?.compare === true

/** Which series a value comes from. Several in one formula are mixed, so nobody stands behind that: `null`. */
function seriesBehind({ trendsFilter = {} }: InsightQuery, order: number): number | null {
  const formulas = formulasOf(trendsFilter)
  if (formulas.length === 0) return order
  const { formula } = formulas[order] ?? formulas[0]!
  const letters = [...new Set(formula.toUpperCase().match(/[A-Z]/g) ?? [])]
  return letters.length === 1 ? letters[0]!.charCodeAt(0) - 65 : null
}

export function trendActors(query: InsightQuery, { result, day }: TrendPoint): Actors | null {
  const series = seriesBehind(query, result.order ?? 0)
  if (series === null) return null
  return {
    title: title(result.custom_name || result.label, text(result.breakdown_value), day),
    source: insightActors(query, {
      day,
      series,
      breakdown: breakdown(result.breakdown_value),
      compare: isCompared(query) ? (result.compare_label ?? 'current') : undefined,
    }),
  }
}

export function lifecycleActors(query: InsightQuery, { result, day }: TrendPoint): Actors | null {
  const { status } = result as LifecycleResult
  return {
    title: title(status, day),
    source: insightActors(query, { day, status, series: 0 }),
    choices: [
      { key: 'day', label: 'Day', options: result.days.map((value) => ({ label: value.replace(/(:\d\d):00$/, '$1'), value })) },
      { key: 'status', label: 'State', options: ['new', 'returning', 'resurrecting', 'dormant'].map((value) => ({ label: value[0]!.toUpperCase() + value.slice(1), value })) },
    ],
  }
}

export function stickinessActors(query: InsightQuery, { result, days }: StickinessPoint): Actors {
  const words = (count: number) => `${count} ${query.interval ?? 'day'}${count === 1 ? '' : 's'}`
  return {
    title: title(result.custom_name || result.label, words(days)),
    choices: [{ key: 'day', label: 'How often', options: result.days.map((value) => ({ label: words(value), value })) }],
    source: insightActors(query, {
      day: days,
      series: result.order ?? 0,
      compare: isCompared(query) ? (result.compare_label ?? 'current') : undefined,
    }),
  }
}

/** The server counts the periods of one breakdown value, but the result has all values in a row. */
export const retentionActors =
  (results: readonly RetentionResult[]) =>
  (query: InsightQuery, { result, cohort, period }: RetentionPoint): Actors => {
    const before = results.slice(0, cohort).filter(({ breakdown_value }) => breakdown_value === result.breakdown_value)
    return {
      // The server gives the whole group, not only those who came back in one period.
      title: title(`Started on ${result.date.slice(0, 10)}`, text(result.breakdown_value)),
      source: insightActors(query, { interval: before.length, breakdown: breakdown(result.breakdown_value) }),
      periods: result.values.map(({ label, count }, index) => ({ label: label || `${query.retentionFilter?.period ?? 'Day'} ${index}`, count })),
      period,
    }
  }

export function pathActors(query: InsightQuery, point: PathsPoint): Actors {
  const where =
    point.kind === 'link'
      ? { pathStartKey: point.link.source, pathEndKey: point.link.target }
      : // Everyone at this step came to it, except at the first one.
        point.step <= 1
        ? { pathStartKey: point.id }
        : { pathEndKey: point.id }
  const name = (id: string) => id.replace(/^\d+_/, '')
  return {
    title: point.kind === 'link' ? `${name(point.link.source)} → ${name(point.link.target)}` : name(point.id),
    source: insightActors({ ...query, pathsFilter: { ...query.pathsFilter, ...where } }, {}),
  }
}

/** Of one page or event of paths: all who were there, or only those who went on, or who did nothing more. */
export function nodeActors(query: InsightQuery, { id, name, step }: { id: string; name: string; step: number }, which: 'all' | 'continuing' | 'ended'): Actors {
  const where =
    which === 'ended' ? { pathDropoffKey: id } : which === 'continuing' || step <= 1 ? { pathStartKey: id } : { pathEndKey: id }
  const words = { all: '', continuing: 'Went on', ended: 'Went no further' }[which]
  return { title: title(name, words), source: insightActors({ ...query, pathsFilter: { ...query.pathsFilter, ...where } }, {}) }
}

/** What a step is called where people choose one. */
const stepChoice = (query: InsightQuery): ActorChoice => {
  const steps = (query.series ?? []).map((node, index) => `${index + 1}. ${seriesName(node)}`)
  return {
    key: 'funnelStep',
    label: 'Step',
    options: steps.flatMap((name, index) => [
      { label: `Reached ${name}`, value: index + 1 },
      ...(index > 0 ? [{ label: `Lost before ${name}`, value: -(index + 1) }] : []),
    ]),
  }
}

const funnel = (source: InsightQuery, where: Record<string, unknown>): QueryNode => ({
  kind: 'FunnelsActorsQuery',
  source: clean(source),
  ...drop(where),
})

export const funnelActors = {
  step: (query: InsightQuery, { step, converted, breakdown_value, compare_label }: FunnelPoint): Actors => ({
    title: title(converted ? `Reached step ${step + 1}` : `Lost before step ${step + 1}`, text(breakdown_value)),
    // Steps count from 1. A negative one means those who got lost before it.
    source: funnel(query, {
      funnelStep: converted ? step + 1 : -(step + 1),
      funnelStepBreakdown: breakdown(breakdown_value),
      compare: isCompared(query) ? compare_label : undefined,
    }),
    choices: [stepChoice(query)],
  }),
  trend: (query: InsightQuery, { result, day }: FunnelTrendPoint): Actors | null =>
    day === null
      ? null
      : {
          title: title('Converted', text(result.breakdown_value), day),
          source: funnel(query, {
            funnelTrendsDropOff: false,
            funnelTrendsEntrancePeriodStart: day,
            funnelStepBreakdown: breakdown(result.breakdown_value),
          }),
        },
}

export interface PathsAround {
  label: string
  query: InsightQuery
}

/** The ways of the people of one step of a funnel, by its number from 1. A negative one is those who got lost before it. */
export function pathsAround(funnel: InsightQuery, step: number): PathsAround[] {
  const query = clean(funnel)
  // Nobody knows when an optional step was.
  if (step > 0 && optionalSteps(query).includes(step - 1)) return []
  const paths = (type: string): InsightQuery => ({
    ...defaultQuery('PathsQuery'),
    ...(query.dateRange && { dateRange: query.dateRange }),
    pathsFilter: { ...defaultQuery('PathsQuery').pathsFilter, includeEventTypes: ['$pageview', 'custom_event'] },
    funnelPathsFilter: { funnelPathType: type, funnelStep: step, funnelSource: query },
  })
  return [
    // Nothing leads to the first step.
    ...(step === 1 ? [] : [{ label: step > 0 ? 'Show user paths leading to step' : 'Show user paths before dropoff', query: paths('funnel_path_before_step') }]),
    ...(step > 1 ? [{ label: 'Show user paths between previous step and this step', query: paths('funnel_path_between_steps') }] : []),
    { label: step > 0 ? 'Show user paths after step' : 'Show user paths after dropoff', query: paths('funnel_path_after_step') },
  ]
}
