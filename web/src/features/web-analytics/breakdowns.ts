import type { PropertyFilter } from '@/components/property-filter'

/** A breakdown of `WebStatsTableQuery`, and the conditions that a click on a value adds. */
export interface Breakdown {
  id: string
  label: string
  /** Heading of the first column. */
  name: string
  withBounces?: boolean
  withTime?: boolean
  filters?: (value: unknown, clean: boolean) => PropertyFilter[]
}

const condition = (type: 'event' | 'session', key: string, value: unknown): PropertyFilter =>
  (value === null || value === undefined
    ? { type, key, operator: 'is_not_set' }
    : { type, key, operator: 'exact', value: [value] }) as PropertyFilter

const by = (type: 'event' | 'session', key: string) => (value: unknown) => [condition(type, key, value)]
const parts = (...keys: string[]) => (value: unknown) =>
  Array.isArray(value) ? keys.map((key, index) => condition('event', key, value[index])) : []

const cleanPath = (type: 'event' | 'session', key: string) => (value: unknown, clean: boolean) =>
  clean
    ? [{ type, key, operator: 'is_cleaned_path_exact', value: toText(value) } as PropertyFilter]
    : [condition(type, key, value)]

const utm = (id: string, label: string, key: string): Breakdown => ({
  id,
  label,
  name: label,
  withBounces: true,
  filters: by('session', `$entry_${key}`),
})

export const PAGES: Breakdown[] = [
  { id: 'Page', label: 'Pages', name: 'Path', withBounces: true, withTime: true, filters: cleanPath('event', '$pathname') },
  { id: 'InitialPage', label: 'Entry pages', name: 'Path', withBounces: true, filters: cleanPath('session', '$entry_pathname') },
  { id: 'ExitPage', label: 'Exit pages', name: 'Path', filters: cleanPath('session', '$end_pathname') },
  { id: 'PreviousPage', label: 'Previous pages', name: 'Previous page' },
  { id: 'ExternalClicks', label: 'Outbound clicks', name: 'Link' },
  { id: 'FrustrationMetrics', label: 'Frustrating pages', name: 'Path', filters: cleanPath('event', '$pathname') },
]

export const SOURCES: Breakdown[] = [
  { id: 'InitialChannelType', label: 'Channels', name: 'Channel', withBounces: true, filters: by('session', '$channel_type') },
  {
    id: 'InitialReferringDomain',
    label: 'Referrers',
    name: 'Domain',
    withBounces: true,
    filters: by('session', '$entry_referring_domain'),
  },
  { id: 'InitialReferringURL', label: 'Referrer URLs', name: 'URL' },
  utm('InitialUTMSource', 'UTM source', 'utm_source'),
  utm('InitialUTMMedium', 'UTM medium', 'utm_medium'),
  utm('InitialUTMCampaign', 'UTM campaign', 'utm_campaign'),
  utm('InitialUTMContent', 'UTM content', 'utm_content'),
  utm('InitialUTMTerm', 'UTM term', 'utm_term'),
  { id: 'InitialUTMSourceMediumCampaign', label: 'Source / medium / campaign', name: 'Source / medium / campaign', withBounces: true },
]

export const DEVICES: Breakdown[] = [
  { id: 'DeviceType', label: 'Device types', name: 'Device type', filters: by('event', '$device_type') },
  { id: 'Browser', label: 'Browsers', name: 'Browser', filters: by('event', '$browser') },
  { id: 'OS', label: 'Systems', name: 'System', filters: by('event', '$os') },
  { id: 'Viewport', label: 'Window sizes', name: 'Window size', filters: parts('$viewport_width', '$viewport_height') },
]

export const PLACES: Breakdown[] = [
  { id: 'Map', label: 'Map', name: 'Country', filters: by('event', '$geoip_country_code') },
  { id: 'Country', label: 'Countries', name: 'Country', filters: by('event', '$geoip_country_code') },
  { id: 'Region', label: 'Regions', name: 'Region', filters: parts('$geoip_country_code', '$geoip_subdivision_1_code') },
  { id: 'City', label: 'Cities', name: 'City', filters: parts('$geoip_country_code', '$geoip_city_name') },
  { id: 'Language', label: 'Languages', name: 'Language' },
  { id: 'Timezone', label: 'Time zones', name: 'Offset' },
]

const countries = new Intl.DisplayNames('en', { type: 'region', fallback: 'code' })
const languages = new Intl.DisplayNames('en', { type: 'language', fallback: 'code' })
const nameFrom = (names: Intl.DisplayNames, code: string) => {
  try {
    return names.of(code) ?? code
  } catch {
    return code
  }
}

export const NOT_SET = '(not set)'
export const countryName = (code: unknown) => (typeof code === 'string' ? nameFrom(countries, code) : NOT_SET)

const toText = (value: unknown) => (typeof value === 'string' ? value : JSON.stringify(value))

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
