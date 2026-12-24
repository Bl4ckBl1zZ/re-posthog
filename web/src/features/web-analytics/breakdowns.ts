import type { PropertyFilter } from '@/components/property-filter'
import { countryNameOf, type IconKind } from '@/components/value-icons'

import type { Drill } from './toggle'

/** A breakdown of `WebStatsTableQuery`, and the conditions that a click on a value sets. */
export interface Breakdown {
  /** Part of the settings page of web analytics that changes how the values are made. */
  settings?: { label: string; hash: string }
  id: string
  /** Heading of the tile and name of the table. */
  title: string
  /** In the row of tabs. */
  tab: string
  /** Heading of the first column. */
  name: string
  withBounces?: boolean
  withTime?: boolean
  drill?: (value: unknown, clean: boolean) => Drill
  /** The tab that shows more about a value, once the page is filtered by it. */
  next?: string
  /** What a chart is split by. Without it there is only a table. */
  property?: { type: 'event' | 'session'; key: string }
  /** Explains the tile. */
  about?: string
}

type Source = 'event' | 'session'

const condition = (type: Source, key: string, value: unknown): PropertyFilter =>
  (value === null || value === undefined
    ? { type, key, operator: 'is_not_set' }
    : { type, key, operator: 'exact', value: [value] }) as PropertyFilter

/** The server shows addresses without what is behind `?` and `#`, so the pattern allows both. */
const address = (type: Source, key: string, value: unknown): PropertyFilter =>
  ({ type, key, operator: 'regex', value: `^${toText(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}($|\\?|#)` })

const path = (type: Source, key: string, value: unknown, clean: boolean): PropertyFilter =>
  clean ? { type, key, operator: 'is_cleaned_path_exact', value: toText(value) } : condition(type, key, value)

const plain = (type: Source, key: string): Pick<Breakdown, 'drill' | 'property'> => ({
  property: { type, key },
  drill: (value) => ({ filters: [condition(type, key, value)] }),
})
const paths = (type: Source, key: string): Pick<Breakdown, 'drill' | 'property'> => ({
  property: { type, key },
  drill: (value, clean) => ({ filters: [path(type, key, value, clean)] }),
})

/** `source / medium / campaign`, with `(none)` for what is missing. */
function campaign(value: unknown): Drill {
  const [source = '', medium = '', name = ''] = toText(value).split(' / ')
  const known = (text: string) => text !== '' && text !== '(none)'
  const filters = [
    ...(source.startsWith('referrer:')
      ? [condition('session', '$entry_referring_domain', source.slice('referrer:'.length))]
      : known(source)
        ? [condition('session', '$entry_utm_source', source)]
        : []),
    ...(known(medium) ? [condition('session', '$entry_utm_medium', medium)] : []),
    ...(known(name) ? [condition('session', '$entry_utm_campaign', name)] : []),
  ]
  return { filters: filters.length > 0 ? filters : [condition('session', '$entry_utm_source', null)] }
}

/** Part of a place, with the country around it: codes of regions and names of cities are not the same everywhere. */
const inCountry = (key: string): Pick<Breakdown, 'drill' | 'property'> => ({
  property: { type: 'event', key },
  drill: (value) => {
    const [country, part] = value as [string | null, string | null]
    return {
      around: [condition('event', '$geoip_country_code', country)],
      filters: [condition('event', key, part)],
    }
  },
})

const utm = (id: string, name: string, title: string, key: string, next?: string): Breakdown => ({
  id,
  title,
  tab: name,
  name,
  withBounces: true,
  ...plain('session', `$entry_${key}`),
  ...(next && { next }),
  about: `Where visitors come from, by the ${name} of the address that they opened first.`,
})

export const PAGES: Breakdown[] = [
  {
    id: 'Page',
    title: 'Paths',
    tab: 'Path',
    name: 'Path',
    withBounces: true,
    withTime: true,
    ...paths('event', '$pathname'),
    about: 'Which pages people see. The bounce rate is the share of visitors who left without doing anything else.',
  },
  {
    id: 'InitialPage',
    title: 'Entry paths',
    tab: 'Entry path',
    name: 'Path',
    withBounces: true,
    ...paths('session', '$entry_pathname'),
    about: 'The pages on which sessions begin.',
  },
  {
    id: 'ExitPage',
    title: 'End paths',
    tab: 'End path',
    name: 'Path',
    ...paths('session', '$end_pathname'),
    about: 'The last page of each session.',
  },
  {
    id: 'ExternalClicks',
    title: 'Outbound link clicks',
    tab: 'Outbound clicks',
    name: 'Link',
    drill: (value) => ({ filters: [address('session', '$last_external_click_url', value)] }),
    about: 'Links to other sites that visitors press. A click on a row shows the sessions that ended with that link.',
  },
  { id: 'PreviousPage', title: 'Previous pages', tab: 'Previous page', name: 'Previous page', about: 'Where people were before each page: another page of yours, or the site that they came from.' },
]

export const SOURCES: Breakdown[] = [
  {
    id: 'InitialChannelType',
    title: 'Channels',
    tab: 'Channel',
    name: 'Channel',
    withBounces: true,
    ...plain('session', '$channel_type'),
    next: 'InitialReferringDomain',
    about: 'The kind of place that visitors come from, worked out from the referrer and the UTM parameters.',
    settings: { label: 'Customize channel types', hash: 'channel-type' },
  },
  {
    id: 'InitialReferringDomain',
    title: 'Referrers',
    tab: 'Referring domain',
    name: 'Domain',
    withBounces: true,
    ...plain('session', '$entry_referring_domain'),
    next: 'InitialReferringURL',
    about: 'The sites that visitors come from.',
  },
  {
    id: 'InitialReferringURL',
    title: 'Referrer URLs',
    tab: 'Referring URL',
    name: 'URL',
    property: { type: 'event', key: '$session_entry_referrer' },
    drill: (value) => ({ filters: [value === null ? condition('event', '$session_entry_referrer', null) : address('event', '$session_entry_referrer', value)] }),
    about: 'The pages of other sites that visitors come from.',
  },
  utm('InitialUTMSource', 'UTM source', 'UTM sources', 'utm_source', 'InitialUTMMedium'),
  utm('InitialUTMMedium', 'UTM medium', 'UTM medium', 'utm_medium', 'InitialUTMCampaign'),
  utm('InitialUTMCampaign', 'UTM campaign', 'UTM campaigns', 'utm_campaign', 'InitialUTMContent'),
  utm('InitialUTMContent', 'UTM content', 'UTM content', 'utm_content', 'InitialUTMTerm'),
  utm('InitialUTMTerm', 'UTM term', 'UTM terms', 'utm_term'),
  {
    id: 'InitialUTMSourceMediumCampaign',
    title: 'Source / medium / campaign',
    tab: 'UTM s/m/c',
    name: 'Source / medium / campaign',
    withBounces: true,
    drill: campaign,
    next: 'InitialUTMContent',
    about: 'The three UTM parameters together. Without a source, the referring site stands in its place.',
  },
]

export const DEVICES: Breakdown[] = [
  { id: 'DeviceType', title: 'Device types', tab: 'Device type', name: 'Device type', ...plain('event', '$device_type'), next: 'Browser' },
  { id: 'Browser', title: 'Browsers', tab: 'Browser', name: 'Browser', ...plain('event', '$browser'), next: 'OS' },
  { id: 'InAppBrowser', title: 'In-app browsers', tab: 'In-app browser', name: 'App', ...plain('event', '$webview_app'), next: 'OS' },
  { id: 'OS', title: 'Operating systems', tab: 'OS', name: 'OS', ...plain('event', '$os'), next: 'Viewport' },
  {
    id: 'Viewport',
    title: 'Viewports',
    tab: 'Viewport',
    name: 'Viewport',
    drill: (value) => {
      const [width, height] = value as [number | null, number | null]
      return { filters: [condition('event', '$viewport_width', width), condition('event', '$viewport_height', height)] }
    },
  },
]

export const PLACES: Breakdown[] = [
  { id: 'Map', title: 'World map', tab: 'Map', name: 'Country', ...plain('event', '$geoip_country_code'), next: 'Region' },
  { id: 'Country', title: 'Countries', tab: 'Countries', name: 'Country', ...plain('event', '$geoip_country_code'), next: 'Region' },
  { id: 'Region', title: 'Regions', tab: 'Regions', name: 'Region', ...inCountry('$geoip_subdivision_1_code'), next: 'City' },
  { id: 'City', title: 'Cities', tab: 'Cities', name: 'City', ...inCountry('$geoip_city_name') },
  {
    id: 'Language',
    title: 'Languages',
    tab: 'Languages',
    name: 'Language',
    // A row stands for the whole language, and names the region that most of its people have.
    drill: (value) => ({
      filters: [
        value === null
          ? condition('event', '$browser_language', null)
          : { type: 'event', key: '$browser_language', operator: 'regex', value: `^${toText(value).split('-')[0]}(-|$)` },
      ],
    }),
  },
  {
    id: 'Timezone',
    title: 'Time zones',
    tab: 'Time zones',
    name: 'Offset',
    // The browser says how many minutes UTC is ahead.
    drill: (value) => ({ filters: [condition('event', '$timezone_offset', value === null ? null : 0 - Number(value) * 60)] }),
  },
]

export const FRUSTRATION: Breakdown = {
  id: 'FrustrationMetrics',
  title: 'Frustrating pages',
  tab: 'Frustrating pages',
  name: 'Path',
  ...paths('event', '$pathname'),
  about:
    'Pages with rage clicks, dead clicks and errors. A rage click is more than three clicks on one place within a second. A dead click does nothing. Errors are exceptions of the page.',
}

const languages = new Intl.DisplayNames('en', { type: 'language', fallback: 'code' })
const nameFrom = (names: Intl.DisplayNames, code: string) => {
  try {
    return names.of(code) ?? code
  } catch {
    return code
  }
}

export const NOT_SET = '(not set)'
export const countryName = (code: unknown) => (typeof code === 'string' ? countryNameOf(code) : NOT_SET)

function toText(value: unknown): string {
  return typeof value === 'string' ? value : JSON.stringify(value)
}

/** What the picture before a value is made from. */
export function pictureOf(breakdown: string, value: unknown): { kind: IconKind; value: string } | null {
  const of = (kind: IconKind, one: unknown) => (typeof one === 'string' && one !== '' ? { kind, value: one } : null)
  switch (breakdown) {
    case 'DeviceType':
      return of('device', value)
    case 'Browser':
      return of('browser', value)
    case 'InAppBrowser':
      return of('app', value)
    case 'OS':
      return of('system', value)
    case 'Country':
    case 'Map':
      return of('country', value)
    case 'Region':
    case 'City':
      return Array.isArray(value) ? of('country', value[0]) : null
    case 'Language':
      return typeof value === 'string' && value !== '' ? of('country', countryOfLanguage(value)) : null
    default:
      return null
  }
}

/** Where a language is spoken: of "de-AT" Austria, and of "de" the country with the most who do. */
function countryOfLanguage(code: string): string | undefined {
  try {
    return new Intl.Locale(code).maximize().region
  } catch {
    return undefined
  }
}

/** A value as people read it. */
export function showValue(breakdown: string, value: unknown): string {
  if (breakdown === 'Viewport' && Array.isArray(value)) return value.join(' × ')
  if (breakdown === 'Region' && Array.isArray(value)) {
    return `${String(value[2] ?? value[1] ?? NOT_SET)}, ${countryName(value[0])}`
  }
  if (breakdown === 'City' && Array.isArray(value)) return `${String(value[1] ?? NOT_SET)}, ${countryName(value[0])}`
  if (value === null || value === undefined || value === '') return NOT_SET
  if (breakdown === 'Country' || breakdown === 'Map') return countryName(value)
  if (breakdown === 'Language') return nameFrom(languages, toText(value))
  if (breakdown === 'Timezone') {
    const minutes = Math.round(Math.abs(Number(value)) * 60)
    const clock = `${String(Math.floor(minutes / 60)).padStart(2, '0')}:${String(minutes % 60).padStart(2, '0')}`
    return `UTC${Number(value) < 0 ? '−' : '+'}${clock}`
  }
  if (value === '$direct') return 'Direct'
  if (breakdown === 'InitialUTMSourceMediumCampaign') return toText(value).replace(/^referrer:/, '')
  return toText(value)
}
