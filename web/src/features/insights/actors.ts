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

import { defaultQuery, formulasOf, type InsightQuery, isInsightQuery, optionalSteps, runnable } from './query'

/** The persons, or groups, behind one value of a chart. */
export interface Actors {
  title: string
  /** `source` of an `ActorsQuery`. */
  source: QueryNode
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

export function trendActors(query: InsightQuery, { result, day }: TrendPoint): Actors | null {
  // A formula mixes several series, so nobody stands behind its value.
  if (formulasOf(query.trendsFilter ?? {}).length > 0) return null
  return {
    title: title(result.custom_name || result.label, text(result.breakdown_value), day),
    source: insightActors(query, {
      day,
      series: result.order ?? 0,
      breakdown: breakdown(result.breakdown_value),
      compare: isCompared(query) ? (result.compare_label ?? 'current') : undefined,
    }),
  }
}

export function lifecycleActors(query: InsightQuery, { result, day }: TrendPoint): Actors | null {
  const { status } = result as LifecycleResult
  return { title: title(status, day), source: insightActors(query, { day, status, series: 0 }) }
}

export function stickinessActors(query: InsightQuery, { result, days }: StickinessPoint): Actors {
  return {
    title: title(result.custom_name || result.label, `${days} ${query.interval ?? 'day'}${days === 1 ? '' : 's'}`),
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
  (query: InsightQuery, { result, cohort }: RetentionPoint): Actors => {
    const before = results.slice(0, cohort).filter(({ breakdown_value }) => breakdown_value === result.breakdown_value)
    return {
      // The server gives the whole group, not only those who came back in one period.
      title: title(`Started on ${result.date.slice(0, 10)}`, text(result.breakdown_value)),
      source: insightActors(query, { interval: before.length, breakdown: breakdown(result.breakdown_value) }),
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

/** The ways of the people of one step of a funnel. Empty for other values, and for parts of a step. */
export function pathsAround(source: QueryNode): PathsAround[] {
  const { source: funnel, funnelStep: step, funnelStepBreakdown, compare } = source
  if (source.kind !== 'FunnelsActorsQuery' || !isInsightQuery(funnel as QueryNode) || typeof step !== 'number') return []
  if (funnelStepBreakdown !== undefined || compare === 'previous') return []
  const query = funnel as InsightQuery
  // Nobody knows when an optional step was.
  if (step > 0 && optionalSteps(query).includes(step - 1)) return []
  const paths = (type: string): InsightQuery => ({
    ...defaultQuery('PathsQuery'),
    ...(query.dateRange && { dateRange: query.dateRange }),
    pathsFilter: { ...defaultQuery('PathsQuery').pathsFilter, includeEventTypes: ['$pageview', 'custom_event'] },
    funnelPathsFilter: { funnelPathType: type, funnelStep: step, funnelSource: query },
  })
  return [
    { label: step > 0 ? 'Paths to this step' : 'Paths before they got lost', query: paths('funnel_path_before_step') },
    ...(step > 1 ? [{ label: 'Paths from the step before', query: paths('funnel_path_between_steps') }] : []),
    { label: step > 0 ? 'Paths after this step' : 'Paths after they got lost', query: paths('funnel_path_after_step') },
  ]
}
