export type BreakdownType = 'event' | 'person' | 'group' | 'session' | 'hogql' | 'cohort' | 'event_metadata'

export interface Breakdown {
  property: string
  type: BreakdownType
  group_type_index?: number
  /** Puts numbers into this many ranges. */
  histogram_bin_count?: number
  /** Ignores a slash at the end of addresses. */
  normalize_url?: boolean
}

/**
 * `breakdownFilter` of a query, as PostHog stores it. One breakdown can be in `breakdown` and
 * `breakdown_type`, and up to three in `breakdowns`. Cohorts are only possible in the first form.
 */
export interface BreakdownFilter {
  breakdown?: string | number | (string | number)[] | null
  breakdown_type?: BreakdownType | null
  breakdown_group_type_index?: number | null
  breakdown_histogram_bin_count?: number | null
  breakdown_normalize_url?: boolean | null
  breakdowns?: Breakdown[] | null
  /** How many values are shown. The rest is "Other". */
  breakdown_limit?: number | null
  breakdown_hide_other_aggregation?: boolean | null
}

export const DEFAULT_LIMIT = 25

/** Properties of either form. Cohorts are in `cohortsOf`. */
export function breakdownsOf(filter: BreakdownFilter): Breakdown[] {
  if (filter.breakdowns?.length) return filter.breakdowns
  const { breakdown, breakdown_type: type } = filter
  if (breakdown === undefined || breakdown === null || type === 'cohort') return []
  const keys = Array.isArray(breakdown) ? breakdown : [breakdown]
  return keys.map((key) => ({
    property: String(key),
    type: type ?? 'event',
    ...(typeof filter.breakdown_group_type_index === 'number' && { group_type_index: filter.breakdown_group_type_index }),
    ...(filter.breakdown_histogram_bin_count && { histogram_bin_count: filter.breakdown_histogram_bin_count }),
    ...(filter.breakdown_normalize_url && { normalize_url: true }),
  }))
}

/** Ids of cohorts, or `all` for everyone. */
export function cohortsOf({ breakdown, breakdown_type }: BreakdownFilter): (string | number)[] {
  if (breakdown_type !== 'cohort' || breakdown === undefined || breakdown === null) return []
  return Array.isArray(breakdown) ? breakdown : [breakdown]
}

/** The settings that belong to all breakdowns, such as the limit. */
function rest({ breakdown_limit, breakdown_hide_other_aggregation }: BreakdownFilter): BreakdownFilter {
  return {
    ...(breakdown_limit !== undefined && { breakdown_limit }),
    ...(breakdown_hide_other_aggregation !== undefined && { breakdown_hide_other_aggregation }),
  }
}

/** `single` writes the first form, the only one that funnels know. */
export function withBreakdowns(filter: BreakdownFilter, breakdowns: Breakdown[], single: boolean): BreakdownFilter {
  const [first] = breakdowns
  if (!first) return {}
  if (!single) return { ...rest(filter), breakdowns }
  return {
    ...rest(filter),
    breakdown: first.property,
    breakdown_type: first.type,
    ...(first.group_type_index !== undefined && { breakdown_group_type_index: first.group_type_index }),
    ...(first.histogram_bin_count !== undefined && { breakdown_histogram_bin_count: first.histogram_bin_count }),
    ...(first.normalize_url && { breakdown_normalize_url: true }),
  }
}

export function withCohorts(filter: BreakdownFilter, cohorts: (string | number)[]): BreakdownFilter {
  return cohorts.length === 0 ? {} : { ...rest(filter), breakdown: cohorts, breakdown_type: 'cohort' }
}
