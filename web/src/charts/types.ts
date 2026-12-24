/**
 * Results that queries produce and charts draw.
 *
 * The shapes follow PostHog's query results for trends, funnels, retention and
 * paths, so a saved insight can be drawn from either. Fields PostHog has but
 * charts do not use are left out; extra fields are ignored.
 */

export type Interval = 'second' | 'minute' | 'hour' | 'day' | 'week' | 'month' | 'quarter' | 'year'

export type BreakdownValue = string | number | null | (string | number | null)[]

/** PostHog's marker for the row that groups the remaining breakdown values. */
export const BREAKDOWN_OTHER = '$$_posthog_breakdown_other_$$'
/** PostHog's marker for events without the breakdown property. */
export const BREAKDOWN_NULL = '$$_posthog_breakdown_null_$$'

/**
 * One line or bar set of a trends query.
 *
 * `days` holds the start of each period, one per value in `data`:
 * - `2024-11-03` for day and longer periods
 * - `2024-11-03 14:00:00` for shorter ones, in the project's time zone. When the
 *   clock goes back, the repeated hour appears twice in a row.
 * - or an instant with offset, such as `2024-11-03T06:00:00Z`
 */
export interface TrendResult {
  /** With a breakdown, PostHog puts the value in it: "Chrome", or "$pageview - Chrome" with several series. */
  label: string
  /** The name somebody gave the series. Wins over the event name. */
  custom_name?: string | null
  /** null means no value, which is drawn as a gap. Use 0 for "nothing happened". */
  data: (number | null)[]
  days: string[]
  /** Total over all periods. */
  count: number
  /** One value for the whole range; used by bars, pie, number, map and table. */
  aggregated_value?: number | null
  /** The value, or the id when the breakdown is by cohort. */
  breakdown_value?: BreakdownValue
  /** 'previous' marks the comparison period. It is matched to the current series by order and breakdown. */
  compare_label?: 'current' | 'previous'
  /** Position of the series in the query. Decides the colour, so keep it stable. */
  order?: number
  /** What somebody chose for this result, in place of what the charts choose. */
  look?: ResultLook
}

export interface ResultLook {
  /** Colour, dash and marker: 0 to 7 are the eight colours. */
  slot?: number
  label?: string
  /** The axis of a line or of bars. 0, the first, is on the left. */
  axis?: number
  /** Any CSS colour, in place of that of the slot. */
  color?: string
  /** Drawn in another way than the rest of the chart, such as a line over bars. */
  display?: 'line' | 'area' | 'bar'
  /** In place of the format of the chart. */
  format?: ValueFormat
  /** A straight line through it. */
  trend?: boolean
  /** Whether its values are written at the points, whatever the chart does. */
  showValues?: boolean
  /** Does not count in the total at the pointer, such as a rate beside counts. */
  leftOutOfTotal?: boolean
}

/** What can be chosen for one axis. What is missing is as for the whole chart. */
export interface AxisLook {
  log?: boolean | undefined
  range?: ValueRange | undefined
  /** Text beside it. */
  name?: string | undefined
  format?: ValueFormat | undefined
  /** Lines across the chart, only for the one on the left. */
  grid?: boolean | undefined
  /** Numbers beside it. */
  labels?: boolean | undefined
}

/** The axis at the bottom. */
export interface BottomAxisLook {
  /** Text below it. Default true. */
  labels?: boolean | undefined
  /** The line itself. Default true. */
  border?: boolean | undefined
  /** Turns the text, in degrees. */
  rotation?: number | undefined
  /** Form of the dates, such as `MMM D, YYYY`. Only for charts over time. */
  dates?: string | undefined
}

/** How `showValues` writes the values. */
export interface ValueTextLook {
  /** In the middle of a bar instead of at its end. */
  position?: 'end' | 'center' | undefined
  /** A box behind the text. Without it, the text has an edge in the colour of the page. */
  background?: boolean | undefined
  /** Any CSS colours. */
  color?: string | undefined
  backgroundColor?: string | undefined
  /** In pixels. Default 12. */
  size?: number | undefined
  /** In degrees. */
  rotation?: number | undefined
}

/** The first axis. With a log scale or shares of 100% it always covers all values. */
export interface ValueRange {
  /** Bars always start at zero. Default true. */
  fromZero?: boolean
  /** Only without `fromZero`. The axis ends at round numbers around these. */
  min?: number | undefined
  max?: number | undefined
}

export interface TrendsResponse {
  results: TrendResult[]
  interval: Interval
  timezone: string
}

/** The spread of a number in one period of one series. A period without events has a `count` of 0. */
export interface BoxPlotResult {
  day: string
  count: number
  min: number
  p25: number
  median: number
  p75: number
  max: number
  mean: number
  series_index: number
  series_label: string
}

/** Events or persons by day of the week (`row`, 1 is Monday) and hour (`column`). Missing ones are 0. */
export interface WeekResult {
  data: { row: number; column: number; value: number }[]
  rowAggregations: { row: number; value: number }[]
  columnAggregations: { column: number; value: number }[]
  allAggregations: number
}

/** Counts per lifecycle state. Dormant values are negative. */
export interface LifecycleResult extends TrendResult {
  status: 'new' | 'returning' | 'resurrecting' | 'dormant'
}

/** `days` are the numbers of active periods, starting at 1. */
export interface StickinessResult {
  label: string
  custom_name?: string | null
  /** All persons in the series; what percentages are of. */
  count: number
  /** Persons per number of days, or in cumulative mode those with that many days or more. */
  data: number[]
  /** "2 days", or "2 days or more" in cumulative mode. */
  labels?: string[]
  days: number[]
  breakdown_value?: BreakdownValue
  compare_label?: 'current' | 'previous'
  order?: number
  look?: ResultLook
}

/** One step of a funnel, or of one breakdown value of a funnel. */
export interface FunnelStep {
  name: string
  custom_name?: string | null
  /** Zero-based position. */
  order: number
  /** Persons or groups that reached this step. */
  count: number
  /** Seconds since the previous step; null on the first. */
  average_conversion_time: number | null
  median_conversion_time: number | null
  /** Name to show for `breakdown_value`, which is an id for cohorts. */
  breakdown?: BreakdownValue
  breakdown_value?: BreakdownValue
  look?: ResultLook
  /** Set on every step when periods are compared. */
  compare_label?: 'current' | 'previous'
}

/**
 * One list of steps, or one list per breakdown value. When periods are compared,
 * the flat list holds the steps of both, and the nested one a list for each.
 */
export type FunnelStepsResult = FunnelStep[] | FunnelStep[][]

/** Time to convert. Each bin is [start in seconds, count]. */
export interface FunnelTimeToConvertResult {
  bins: [number, number][]
  average_conversion_time: number | null
  median_conversion_time: number | null
  compare_label?: 'current' | 'previous'
}

/** Conversion over time. `data` holds percentages, 0 to 100. PostHog sends no label or order. */
export interface FunnelTrendResult extends Omit<TrendResult, 'label'> {
  label?: string
  reached_from_step_count?: number[]
  reached_to_step_count?: number[]
}

export interface RetentionValue {
  count: number
  /** Set when the query sums or averages a property instead of counting. */
  aggregation_value?: number | null
  /** "Day 1", or "Day 1-3" for a custom bracket, which also tells when it ends. */
  label?: string
}

/** One cohort. `values[0]` is the cohort's size. */
export interface RetentionResult {
  /** Start of the cohort's period, as an instant with offset. */
  date: string
  label: string
  values: RetentionValue[]
  /** null on every cohort when there is no breakdown. */
  breakdown_value?: string | number | null
  look?: ResultLook
}

/** Names start with their step: `1_/home`, `2_/pricing`. */
export interface PathsLink {
  source: string
  target: string
  value: number
  /** Milliseconds between the two. */
  average_conversion_time: number
}

/** PostHog's axis formats. `percentage` is 0 to 100, `percentage_scaled` 0 to 1, `duration` seconds. */
export type ValueFormatKind =
  | 'numeric'
  | 'short'
  | 'duration'
  | 'duration_ms'
  | 'percentage'
  | 'percentage_scaled'
  | 'currency'

export interface ValueFormat {
  kind: ValueFormatKind
  /** ISO 4217 code for `currency`. Default USD. */
  currency?: string
  prefix?: string
  postfix?: string
  decimals?: number
  /** At least as many, such as 2 for 5.00. */
  minDecimals?: number
}

export interface GoalLine {
  label: string
  value: number
  /** Leave the line out while the data stays below it. */
  displayIfCrossed?: boolean
  /** Any CSS colour. */
  color?: string | undefined
  /** Only the line. The pointer still says what it is. */
  hidesLabel?: boolean | undefined
  /** At which end its name is. Default `end`. */
  labelAt?: 'start' | 'end' | undefined
}

export interface Annotation {
  id: string | number
  /** Instant with offset, or a date in the project's time zone. */
  date: string
  content: string
}

/** How notes are drawn: marks below the chart, a line through it as well, or marks only while the mouse is on the chart. */
export type AnnotationStyle = 'markers' | 'lines' | 'hover'

/** A period of a chart where the parent draws the mark of notes itself, to make them there. */
export interface AnnotationPlace {
  /** The start of the period, as in the result. */
  day: string
  title: string
  /** Those in this period. */
  notes: readonly Annotation[]
}

export type LegendPosition = 'top' | 'bottom' | 'left' | 'right'

/** Props every chart takes. */
export interface ChartProps {
  /** Accessible name and file name of exports. Not drawn; the card shows it. */
  title: string
  /** Height in pixels of the drawing without legend. Default 300. */
  height?: number
  locale?: string
  /** Keeps the current drawing, faded, while new data loads. */
  loading?: boolean
  /** Default top. One beside the chart goes below or above it where there is no room. */
  legendPosition?: LegendPosition | undefined
  /** Buttons for table view and export. Default true. */
  toolbar?: boolean
}

export interface TimeProps {
  /** IANA name of the project's time zone. */
  timezone: string
  /** 0 is Sunday, 1 is Monday, as in PostHog. Without it a week starts on the date of its period. */
  weekStart?: 0 | 1
  /** When the result was computed. Periods ending later are shown as in progress. Default now. */
  computedAt?: string
}

export interface LegendProps {
  /** Default: shown for two or more series. */
  legend?: boolean
  /** Hidden series, if the parent keeps them. Keys come from `seriesKey`. */
  hidden?: readonly string[]
  onHiddenChange?: (hidden: string[]) => void
}

/** The value a reader picked, for the list of persons behind it. */
export interface TrendPoint {
  result: TrendResult
  /** Position in `results`. */
  resultIndex: number
  /** Position in `data`, or null when the point is the whole range. */
  index: number | null
  day: string | null
  value: number | null
}

export interface FunnelPoint {
  step: number
  breakdown_value: BreakdownValue | undefined
  compare_label: 'current' | 'previous'
  /** False for those who reached the previous step but not this one. */
  converted: boolean
  count: number
}
