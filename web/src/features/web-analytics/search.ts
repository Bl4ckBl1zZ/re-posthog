import type { PropertyFilter } from '@/components/property-filter'
import type { DateRange } from '@/lib/date-range'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

export type Goal = { customEventName: string } | { actionId: number; name: string }

export const COMPARISONS = ['previous', 'year', 'none'] as const
export type Comparison = (typeof COMPARISONS)[number]

export const INTERVALS = ['hour', 'day', 'week', 'month'] as const
export type ChartInterval = (typeof INTERVALS)[number]

/** `Mobile` also has tablets. */
export const DEVICES = ['Desktop', 'Mobile'] as const
export type Device = (typeof DEVICES)[number]

export const PERCENTILES = ['p75', 'p90', 'p99'] as const
export type Percentile = (typeof PERCENTILES)[number]

export const VITALS = ['INP', 'LCP', 'FCP', 'CLS'] as const
export type Vital = (typeof VITALS)[number]

/** What the pages show, all of it in the address. */
export interface WebSearch {
  from?: string | undefined
  to?: string | undefined
  compare?: Comparison | undefined
  filters?: PropertyFilter[] | undefined
  goal?: Goal | undefined
  /** Whether paths are shown with the replacements of the project. On if missing. */
  clean?: boolean | undefined
  /** Leaves out the team's own people. The usual of the project if missing. */
  external?: boolean | undefined
  /** Host of the site. All if missing. */
  domain?: string | undefined
  device?: Device | undefined
  /** Of all charts. Chosen from the dates if missing. */
  interval?: ChartInterval | undefined
  /** What the chart shows. */
  chart?: string | undefined
  /** The open tabs of the tiles. */
  pages?: string | undefined
  sources?: string | undefined
  devices?: string | undefined
  places?: string | undefined
  hours?: string | undefined
  /** Tiles that show lines instead of a table, with commas. */
  graphs?: string | undefined
  /** Of all tables: a column, with `-` in front for the largest first. */
  sort?: string | undefined
  percentile?: Percentile | undefined
  metric?: Vital | undefined
  /** The page of a page report. */
  url?: string | undefined
  /** Short id of the saved filters that are used. */
  preset?: string | undefined
}

/** What the browser remembers for each project. */
export const REMEMBERED: (keyof WebSearch)[] = [
  'from',
  'to',
  'compare',
  'filters',
  'goal',
  'clean',
  'external',
  'domain',
  'device',
  'interval',
  'chart',
  'pages',
  'sources',
  'devices',
  'places',
  'hours',
  'graphs',
  'sort',
  'percentile',
  'metric',
  'preset',
]

/** What a preset holds, and what is gone when it is cleared. */
export const FILTER_KEYS = ['from', 'to', 'compare', 'filters', 'goal', 'clean', 'external', 'domain', 'device', 'interval'] as const
export type SavedFilters = Pick<WebSearch, (typeof FILTER_KEYS)[number]>

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.every((item: unknown) => typeof item === 'object' && item !== null && 'key' in item && 'type' in item)

const isGoal = (value: unknown): value is Goal => {
  if (typeof value !== 'object' || value === null) return false
  if ('customEventName' in value) return typeof value.customEventName === 'string'
  return 'actionId' in value && typeof value.actionId === 'number' && 'name' in value && typeof value.name === 'string'
}

export const readSearch = (search: Record<string, unknown>): WebSearch => ({
  // The other names are those of links from PostHog.
  from: searchText(search.from ?? search.date_from),
  to: searchText(search.to ?? search.date_to),
  compare: searchOneOf(search.compare, COMPARISONS),
  filters: searchJson(search.filters, isFilters),
  goal: searchJson(search.goal, isGoal),
  clean: searchFlag(search.clean),
  external: searchFlag(search.external),
  domain: searchText(search.domain),
  device: searchOneOf(search.device ?? search.device_type, DEVICES),
  interval: searchOneOf(search.interval, INTERVALS),
  chart: searchText(search.chart),
  pages: searchText(search.pages),
  sources: searchText(search.sources),
  devices: searchText(search.devices),
  places: searchText(search.places),
  hours: searchText(search.hours),
  graphs: searchText(search.graphs),
  sort: searchText(search.sort),
  percentile: searchOneOf(search.percentile, PERCENTILES),
  metric: searchOneOf(search.metric, VITALS),
  url: searchText(search.url ?? search.pageURL),
  preset: searchText(search.preset ?? search.presetId),
})

export const rangeOf = ({ from, to }: Pick<WebSearch, 'from' | 'to'>): DateRange => ({ date_from: from ?? '-7d', date_to: to ?? null })

/** The filters alone, each only if it is set, so that two can be compared. */
export function savedFilters(search: WebSearch): SavedFilters {
  const set = FILTER_KEYS.flatMap((key) => {
    const value = search[key]
    return value === undefined || (Array.isArray(value) && value.length === 0) ? [] : [[key, value] as const]
  })
  return Object.fromEntries(set) as SavedFilters
}

/** The database puts the keys of objects in an order of its own. */
const inOrder = (_: string, value: unknown): unknown =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)))
    : value
const stable = (search: WebSearch) => JSON.stringify(savedFilters(search), inOrder)

export const isSameFilters = (a: WebSearch, b: WebSearch) => stable(a) === stable(b)
export const hasFilters = (search: WebSearch) => Object.keys(savedFilters(search)).length > 0
export const NO_FILTERS = Object.fromEntries(FILTER_KEYS.map((key) => [key, undefined])) as Partial<WebSearch>

/** Puts saved filters in the place of those of the page. Tabs and sorting stay. */
export function withSaved(search: WebSearch, saved: Record<string, unknown>): WebSearch {
  const read = readSearch(saved)
  return { ...search, ...Object.fromEntries(FILTER_KEYS.map((key) => [key, read[key]])) }
}
