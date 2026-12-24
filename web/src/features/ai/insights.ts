import type { QueryNode } from '@/api/query'
import { isComplete } from '@/components/property-filter'
import { DATE_UNITS, type DateRange, isAbsoluteDate, parseRolling } from '@/lib/date-range'

import type { AiState } from './state'

type Place = Pick<AiState, 'filters' | 'search' | 'withoutTests'>

interface Series {
  event: string
  name: string
  math?: string
  math_property?: string
  properties?: object[]
}

interface TrendOptions {
  properties?: object[]
  breakdown?: string
  display?: string
}

const is = (key: string, value: string) => ({ type: 'event', key, operator: 'exact', value: [value] })
export const FAILED = is('$ai_is_error', 'true')

/** What the page is filtered by, for an insight that shows the same. */
function placeOf({ filters, search, withoutTests }: Place) {
  return {
    dateRange: { date_from: filters.date_from, date_to: filters.date_to },
    filterTestAccounts: withoutTests,
    properties: [
      ...(search.filters ?? []).filter(isComplete),
      ...(search.model === undefined ? [] : [is('$ai_model', search.model)]),
      ...(search.user === undefined ? [] : [{ type: 'event_metadata', key: 'distinct_id', operator: 'exact', value: [search.user] }]),
    ],
  }
}

/** Hours of one day or less, days of anything longer. */
const intervalOf = (from: string | null) => (from !== null && /^-\d+(h|M)$|^dStart$|^-1d$/.test(from) ? 'hour' : 'day')

export function trend(ai: Place, series: readonly Series[], { properties = [], breakdown, display }: TrendOptions = {}): QueryNode {
  const place = placeOf(ai)
  return {
    kind: 'TrendsQuery',
    ...place,
    properties: [...place.properties, ...properties],
    interval: intervalOf(place.dateRange.date_from),
    series: series.map(({ name, ...node }) => ({ kind: 'EventsNode', custom_name: name, ...node, name: node.event })),
    ...(breakdown !== undefined && { breakdownFilter: { breakdown_type: 'event', breakdown } }),
    ...(display !== undefined && { trendsFilter: { display } }),
  }
}

/** Text of somebody else in SQL. */
export const quoted = (text: string) => `'${text.replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'`

/** The time of the page as SQL. Of a form that has no short word there, the last 30 days: people can change the text. */
function timeIn({ date_from: from, date_to: to }: DateRange): string {
  if (from === 'all') return 'timestamp <= now()'
  const past = parseRolling(from)
  const start = past
    ? `timestamp > now() - INTERVAL ${past.count} ${DATE_UNITS[past.unit].toUpperCase()}`
    : isAbsoluteDate(from)
      ? `timestamp >= toDateTime(${quoted(from)})`
      : 'timestamp > now() - INTERVAL 30 DAY'
  return isAbsoluteDate(to) ? `${start} AND timestamp <= toDateTime(${quoted(to)})` : start
}

const sql = (query: string): QueryNode => ({ kind: 'HogQLQuery', query })
const TOOLS = "splitByChar(',', ifNull(properties.$ai_tools_called, ''))"

/** How often models asked for each tool, over time. A call can ask for several, which a trend cannot count apart. */
export const toolTrends = ({ filters }: Place) =>
  sql(`SELECT toStartOfDay(timestamp) AS day, arrayJoin(${TOOLS}) AS tool, count() AS calls
FROM events
WHERE event = '$ai_generation' AND ${timeIn(filters)} AND ifNull(properties.$ai_tools_called, '') != ''
GROUP BY day, tool
ORDER BY day, calls DESC
LIMIT 10000`)

/** Which tools the same trace used. */
export const toolPairs = ({ filters }: Place) =>
  sql(`SELECT pair.1 AS tool, pair.2 AS other, count() AS traces
FROM (
    SELECT arrayJoin(arrayFlatten(arrayMap(a -> arrayMap(b -> (a, b), tools), tools))) AS pair
    FROM (
        SELECT trace, groupUniqArray(tool) AS tools
        FROM (
            SELECT properties.$ai_trace_id AS trace, arrayJoin(${TOOLS}) AS tool
            FROM events
            WHERE event = '$ai_generation' AND ${timeIn(filters)} AND ifNull(properties.$ai_tools_called, '') != ''
        )
        GROUP BY trace
    )
)
WHERE pair.1 < pair.2
GROUP BY tool, other
ORDER BY traces DESC
LIMIT 1000`)

export const toolTrend = (ai: Place, tool: string) =>
  trend(ai, [{ event: '$ai_generation', name: `Calls of ${tool}` }], {
    properties: [{ type: 'hogql', key: `has(${TOOLS}, ${quoted(tool)})` }],
  })

export const errorTrends = (ai: Place) => trend(ai, [{ event: '$ai_generation', name: 'Errors' }], { properties: [FAILED], breakdown: '$ai_error_normalized' })
export const errorTrend = (ai: Place, error: string) =>
  trend(ai, [{ event: '$ai_generation', name: 'Errors' }], { properties: [is('$ai_error_normalized', error)] })

export interface Tile {
  id: 'cost' | 'tokens' | 'latency' | 'calls' | 'errors' | 'users' | 'models' | 'costs'
  name: string
  query: QueryNode
}

const calls = { event: '$ai_generation' }

/** The numbers of the dashboard as insights, to open, change and collect. */
export const tiles = (ai: Place): Tile[] => [
  { id: 'cost', name: 'Cost', query: trend(ai, [{ ...calls, name: 'Cost', math: 'sum', math_property: '$ai_total_cost_usd' }]) },
  { id: 'costs', name: 'Cost by model', query: trend(ai, [{ ...calls, name: 'Cost', math: 'sum', math_property: '$ai_total_cost_usd' }], { breakdown: '$ai_model', display: 'ActionsBarValue' }) },
  {
    id: 'tokens',
    name: 'Tokens',
    query: trend(
      ai,
      [
        { ...calls, name: 'Input', math: 'sum', math_property: '$ai_input_tokens' },
        { ...calls, name: 'Output', math: 'sum', math_property: '$ai_output_tokens' },
      ],
      { display: 'ActionsBar' },
    ),
  },
  { id: 'latency', name: 'Latency, 95th percentile', query: trend(ai, [{ ...calls, name: 'Latency', math: 'p95', math_property: '$ai_latency' }]) },
  { id: 'calls', name: 'Calls and errors', query: trend(ai, [{ ...calls, name: 'Calls' }, { ...calls, name: 'Errors', properties: [FAILED] }]) },
  { id: 'errors', name: 'Errors', query: errorTrends(ai) },
  { id: 'users', name: 'Users', query: trend(ai, [{ ...calls, name: 'Users', math: 'dau' }]) },
  { id: 'models', name: 'Calls by model', query: trend(ai, [{ ...calls, name: 'Calls' }], { breakdown: '$ai_model' }) },
]
