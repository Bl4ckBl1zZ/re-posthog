import { describe, expect, test } from 'vitest'

import type { LiveEvent } from '@/features/events/api'
import type { PropertyFilter } from '@/components/property-filter'

import { chartInterval, conditionsOf, graphOf, intervalOf } from './api'
import { DEVICES, PAGES, pictureOf, PLACES, showValue, SOURCES } from './breakdowns'
import { tableOf } from './breakdown-tile'
import { pathCleaner } from './clean-path'
import { hostOf } from './domains'
import { csvOf, fileNames, jsonOf } from './exports'
import { checksOf } from './health'
import { moveCard, readOrder } from './live-page'
import { liveTest } from './live-filters'
import { inWindow, type LiveView, MINUTE, summarise, viewOfEvent, withOther } from './live-window'
import { readAddress, reportSearch, topEvents } from './report'
import { pageOptions } from './report-page'
import { conditions } from './row-links'
import { isSameFilters, readSearch, withSaved } from './search'
import { orderBy, sortOf } from './sorting'
import { isOn, toggleFilters } from './toggle'
import { bandOf } from './vitals-page'
import { zip } from './zip'

const range = (date_from: string, date_to: string | null = null) => ({ date_from, date_to })
const is = (key: string, value: unknown, operator = 'exact', type = 'event') => ({ type, key, operator, value }) as PropertyFilter
const of = (list: typeof PAGES, id: string) => list.find((one) => one.id === id)!

test('periods are short for short ranges', () => {
  const now = new Date('2026-03-11T12:00:00Z')
  for (const [given, expected] of [
    [range('dStart'), 'hour'],
    [range('-24h'), 'hour'],
    [range('-1dStart', '-1dEnd'), 'hour'],
    [range('-7d'), 'day'],
    [range('2026-03-01', '2026-03-10'), 'day'],
    [range('-180d'), 'week'],
    [range('2020-01-01'), 'month'],
    [range('all'), 'month'],
  ] as const) {
    expect(intervalOf(given, now), given.date_from).toBe(expected)
  }
  expect(chartInterval({ interval: 'week' })).toBe('week')
  // Hours of a year are more than the server gives.
  expect(chartInterval({ from: '-365d', interval: 'hour' })).toBe('week')
})

test('values are shown as people read them', () => {
  expect(showValue('Country', 'DE')).toBe('Germany')
  expect(pictureOf('Country', 'DE')).toEqual({ kind: 'country', value: 'DE' })
  expect(pictureOf('Region', ['US', 'CA', 'California'])).toEqual({ kind: 'country', value: 'US' })
  expect(pictureOf('City', [null, null])).toBeNull()
  expect(pictureOf('Language', 'de-AT')).toEqual({ kind: 'country', value: 'AT' })
  expect(pictureOf('Language', 'de')).toEqual({ kind: 'country', value: 'DE' })
  expect(pictureOf('OS', 'Windows')).toEqual({ kind: 'system', value: 'Windows' })
  expect(pictureOf('Page', '/')).toBeNull()
  expect(showValue('Country', null)).toBe('(not set)')
  expect(showValue('City', ['US', null])).toBe('(not set), United States')
  expect(showValue('Timezone', -5.5)).toBe('UTC−05:30')
  expect(showValue('Viewport', [1440, 900])).toBe('1440 × 900')
  expect(showValue('InitialUTMSourceMediumCampaign', 'referrer:a.com / (none) / (none)')).toBe('a.com / (none) / (none)')
})

describe('a click on a row', () => {
  const country = of(PLACES, 'Country').drill!

  test('adds the first value, then a second one, and takes the same one away', () => {
    const one = toggleFilters([], country('DE', true))
    expect(one).toEqual([is('$geoip_country_code', ['DE'])])
    const two = toggleFilters(one, country('FR', true))
    expect(two).toEqual([is('$geoip_country_code', ['DE', 'FR'])])
    // Of several, only the pressed one stays. Pressed again, it is gone too.
    expect(toggleFilters(two, country('FR', true))).toEqual([is('$geoip_country_code', ['FR'])])
    expect(toggleFilters(one, country('DE', true))).toEqual([])
  })

  test('leaves other filters alone', () => {
    const other = is('$browser', ['Chrome'])
    expect(toggleFilters([other], country('DE', true))).toEqual([other, is('$geoip_country_code', ['DE'])])
  })

  test('on a region brings its country along', () => {
    const berlin = of(PLACES, 'Region').drill!(['DE', 'BE', 'Berlin'], true)
    const added = toggleFilters([], berlin)
    expect(added.map(({ key }) => key)).toEqual(['$geoip_country_code', '$geoip_subdivision_1_code'])
    expect(toggleFilters(added, berlin)).toEqual([is('$geoip_country_code', ['DE'])])
  })

  test('works for values that are not set, screens and links', () => {
    const missing = of(DEVICES, 'Browser').drill!(null, true)
    expect(toggleFilters(toggleFilters([is('$browser', ['Chrome'])], missing), missing)).toEqual([])
    const screen = of(DEVICES, 'Viewport').drill!([390, 844], true)
    const added = toggleFilters([], screen)
    expect(added).toHaveLength(2)
    expect(toggleFilters(added, screen)).toEqual([])
    const link = of(PAGES, 'ExternalClicks').drill!('https://a.com/b?c', true)
    expect(toggleFilters(toggleFilters([], link), link)).toEqual([])
    expect(isOn(toggleFilters([], link), link.filters[0]!)).toBe(true)
  })

  test('of source, medium and campaign has a condition for each known part', () => {
    const drill = of(SOURCES, 'InitialUTMSourceMediumCampaign').drill!
    expect(drill('google / cpc / (none)', true).filters.map(({ key }) => key)).toEqual(['$entry_utm_source', '$entry_utm_medium'])
    expect(drill('referrer:a.com / (none) / (none)', true).filters).toEqual([is('$entry_referring_domain', ['a.com'], 'exact', 'session')])
  })
})

describe('the address', () => {
  test('reads links from PostHog', () => {
    expect(readSearch({ date_from: '-30d', device_type: 'Mobile', device: undefined, pageURL: 'https://a.com' })).toMatchObject({
      from: '-30d',
      device: 'Mobile',
      url: 'https://a.com',
    })
  })

  test('saved filters are the same in any order of keys', () => {
    const search = readSearch({ from: '-7d', filters: [{ type: 'event', key: 'a', operator: 'exact', value: ['b'] }], chart: 'views' })
    const stored = { filters: [{ value: ['b'], operator: 'exact', key: 'a', type: 'event' }], from: '-7d' }
    expect(isSameFilters(search, withSaved({}, stored))).toBe(true)
    expect(isSameFilters(search, withSaved({}, { ...stored, from: '-1d' }))).toBe(false)
    // What tiles show is not part of them.
    expect(withSaved(search, { device: 'Desktop' })).toMatchObject({ chart: 'views', device: 'Desktop', filters: undefined, from: undefined })
  })

  test('domain and device are conditions', () => {
    expect(conditionsOf({ domain: 'a.com', device: 'Mobile' })).toEqual([is('$host', ['a.com']), is('$device_type', ['Mobile', 'Tablet'])])
  })

  test('one order for all tables', () => {
    expect(orderBy(sortOf({ sort: '-bounce_rate' }))).toEqual({ orderBy: ['BounceRate', 'DESC'] })
    expect(orderBy(sortOf({ sort: 'views' }))).toEqual({ orderBy: ['Views', 'ASC'] })
    expect(sortOf({ sort: '-toString' })).toBeUndefined()
  })
})

test('a row leads to recordings with what the page is filtered by', () => {
  const search = { device: 'Desktop', filters: [is('$pathname', ['/a', '/b']), is('$browser', ['Chrome'])] } as const
  const row = { filters: [is('$pathname', ['/a'])] }
  expect(conditions({ ...search, filters: [...search.filters] }, row)).toEqual([is('$browser', ['Chrome']), is('$device_type', ['Desktop']), is('$pathname', ['/a'])])
})

test('a graph asks for the same people as the table', () => {
  expect(graphOf(of(DEVICES, 'Browser'), {})).toMatchObject({
    kind: 'TrendsQuery',
    series: [{ kind: 'GroupNode', math: 'dau' }],
    breakdownFilter: { breakdown: '$browser', breakdown_type: 'event' },
  })
})

describe('files', () => {
  const answer = {
    columns: ['context.columns.breakdown_value', 'context.columns.visitors', 'context.columns.ui_fill_fraction'],
    results: [
      ['/a,b', [3, 2], 0.5],
      [null, [1, null], 0.1],
    ],
  }

  test('have the raw numbers, with those before if they are shown', () => {
    expect(tableOf(PAGES[0]!, answer, true)).toEqual({
      columns: ['Path', 'Visitors (current)', 'Visitors (previous)'],
      rows: [
        ['/a,b', 3, 2],
        ['(not set)', 1, null],
      ],
    })
    const table = tableOf(PAGES[0]!, answer, false)
    expect(csvOf(table)).toContain('"/a,b",3')
    expect(JSON.parse(jsonOf(table))).toEqual([
      { Path: '/a,b', Visitors: 3 },
      { Path: '(not set)', Visitors: 1 },
    ])
  })

  test('have names of their own', () => {
    expect(fileNames(['Entry paths', 'Entry paths', 'Source / medium / campaign', '…'])).toEqual([
      'entry-paths.csv',
      'entry-paths-2.csv',
      'source-medium-campaign.csv',
      'tile.csv',
    ])
  })

  test('are in one archive', async () => {
    // The blobs of the test page cannot be read in the newer ways.
    const reader = new FileReader()
    const done = new Promise((resolve) => reader.addEventListener('load', resolve))
    reader.readAsArrayBuffer(zip([{ name: 'a.csv', text: 'ä' }, { name: 'b.csv', text: 'two' }]))
    await done
    const bytes = new Uint8Array(reader.result as ArrayBuffer)
    const view = new DataView(bytes.buffer)
    expect(view.getUint32(0, true)).toBe(0x04034b50)
    // The last record says how many files there are.
    expect(view.getUint32(bytes.length - 22, true)).toBe(0x06054b50)
    expect(view.getUint16(bytes.length - 12, true)).toBe(2)
    // Its position leads to the first entry of the list.
    expect(view.getUint32(view.getUint32(bytes.length - 6, true), true)).toBe(0x02014b50)
    // The size of "ä" in UTF-8.
    expect(view.getUint32(18, true)).toBe(2)
  })
})

test('hosts of addresses in the settings', () => {
  expect(hostOf('https://shop.example.com/de')).toBe('shop.example.com')
  expect(hostOf('https://localhost:3000')).toBe('localhost:3000')
  expect(hostOf('https://*.example.com')).toBeNull()
  expect(hostOf('nonsense')).toBeNull()
})

test('paths are cleaned as on the server', () => {
  const clean = pathCleaner([
    { regex: '/users/\\d+', alias: '/users/<id>' },
    { regex: '/(de|en)/(.*)', alias: '/\\2' },
    { regex: '/price', alias: '/$1' },
    { regex: '(?<', alias: 'broken' },
  ])
  expect(clean('/users/42/edit')).toBe('/users/<id>/edit')
  expect(clean('/de/about')).toBe('/about')
  expect(clean('/price')).toBe('/$1')
})

describe('page reports', () => {
  test('read any address', () => {
    expect(readAddress('https://Shop.example.com/docs/<id>?a=1#b')).toEqual({ host: 'shop.example.com', path: '/docs/<id>' })
    expect(readAddress('example.com')).toEqual({ host: 'example.com', path: '/' })
    expect(readAddress(' /pricing ')).toEqual({ host: null, path: '/pricing' })
  })

  test('are about one page, whatever the other tabs are filtered by', () => {
    const search = { filters: [is('$browser', ['Chrome'])], device: 'Mobile', goal: { customEventName: 'a' }, clean: false, from: '-30d' } as const
    const report = reportSearch({ ...search, filters: [...search.filters] }, 'a.com/b')
    expect(report).toMatchObject({ from: '-30d', device: undefined, goal: undefined, filters: [is('$host', ['a.com']), is('$pathname', ['/b'])] })
    // The chosen site wins over that of the address.
    expect(reportSearch({ domain: 'c.com' }, 'a.com/b').filters).toEqual([is('$pathname', '/b', 'is_cleaned_path_exact')])
    expect(topEvents(report).properties).toContainEqual({ type: 'event_metadata', key: 'event', operator: 'is_not', value: ['$pageview', '$pageleave'] })
  })

  test('offer each cleaned page once', () => {
    const clean = pathCleaner([{ regex: '\\d+', alias: '<id>' }])
    expect(
      pageOptions(
        [
          ['a.com', '/', 100],
          ['a.com', '/docs/1', 60],
          ['a.com', '/docs/2', 50],
        ],
        clean,
      ).map(({ value }) => value),
    ).toEqual(['a.com/docs/<id>', 'a.com/'])
  })
})

describe('live', () => {
  const now = Date.parse('2026-03-11T12:30:30Z')
  const view = (uuid: string, ago: number, change: Partial<LiveView> = {}): LiveView => ({
    ...{ uuid, time: now - ago, visitor: 'ann', path: '/', referrer: null, device: 'Desktop', browser: 'Chrome', country: 'DE' },
    ...change,
  })
  const event = (change: Partial<LiveEvent>): LiveEvent => ({ uuid: 'a', event: '$pageview', distinct_id: 'ann', timestamp: '2026-03-11T12:30:00Z', properties: {}, ...change })

  test('counts each view once, for half an hour', () => {
    const views = inWindow([view('a', 0), view('a', 0), view('b', 29 * MINUTE), view('c', 31 * MINUTE)], now)
    expect(views.map(({ uuid }) => uuid)).toEqual(['a', 'b'])
  })

  test('sums up who is there', () => {
    const views = [
      view('a', 20 * MINUTE),
      view('b', MINUTE, { path: '/docs/1' }),
      view('c', 0, { visitor: 'bob', path: '/docs/2', device: 'Mobile', browser: 'Safari', referrer: 'a.com' }),
      view('d', 10 * MINUTE, { visitor: 'cat' }),
    ]
    const summary = summarise(views, now, (path) => path.replace(/\d+/, '<id>'))
    expect(summary).toMatchObject({ online: 2, visitors: 3, views: 4 })
    expect(summary.minutes).toHaveLength(30)
    expect(summary.minutes.at(-1)).toMatchObject({ fresh: 1, back: 0 })
    // Ann was there before.
    expect(summary.minutes.at(-2)).toMatchObject({ fresh: 0, back: 1 })
    expect(summary.pages).toEqual([
      { value: '/', count: 2, share: 0.5 },
      { value: '/docs/<id>', count: 2, share: 0.5 },
    ])
    expect(summary.devices[0]).toEqual({ value: 'Desktop', count: 2, share: 2 / 3 })
    expect(summary.referrers[0]).toMatchObject({ value: '$direct', count: 3 })
  })

  test('puts small ones together', () => {
    const items = [5, 3, 1, 1].map((count, index) => ({ value: String(index), count, share: count / 10 }))
    expect(withOther(items, 3)).toEqual([items[0], items[1], { value: 'Other', count: 2, share: 0.2 }])
    expect(withOther(items, 4)).toHaveLength(4)
  })

  test('only pages and screens are views', () => {
    expect(viewOfEvent(event({ event: 'signed_up' }))).toBeNull()
    expect(viewOfEvent(event({ event: '$screen', properties: { $screen_name: 'Home' } }))).toMatchObject({ path: 'Home', visitor: 'ann', country: null })
  })

  test('filters events in the browser, if it can', () => {
    const fits = (filters: PropertyFilter[], properties: Record<string, unknown>) => liveTest(filters, (path) => path.replace(/\d+/, '<id>'))?.(properties)
    expect(fits([], {})).toBe(true)
    expect(fits([is('$browser', ['Chrome', 'Safari'])], { $browser: 'Safari' })).toBe(true)
    expect(fits([is('$browser', ['Chrome'])], {})).toBe(false)
    expect(fits([is('$browser', ['Chrome'], 'is_not')], {})).toBe(true)
    expect(fits([is('$os', 'win', 'icontains')], { $os: 'Windows' })).toBe(true)
    expect(fits([is('$pathname', '/a/1', 'is_cleaned_path_exact')], { $pathname: '/a/2' })).toBe(true)
    expect(fits([is('$browser', undefined, 'is_not_set')], { $browser: null })).toBe(true)
    // Only the server knows people, sessions and the order of numbers.
    expect(liveTest([is('email', ['a'], 'exact', 'person')], String)).toBeNull()
    expect(liveTest([is('price', 3, 'gt')], String)).toBeNull()
    expect(liveTest([is('$browser', '(', 'regex')], String)).toBeNull()
  })

  test('cards keep the order that somebody gave them', () => {
    const usual = readOrder([])!
    expect(moveCard(usual, 'minutes', 'referrers').slice(0, 3)).toEqual(['pages', 'referrers', 'minutes'])
    expect(moveCard(usual, 'referrers', 'minutes').slice(0, 3)).toEqual(['referrers', 'minutes', 'pages'])
    expect(readOrder(['events', 'gone', 'pages'])).toEqual(['events', 'pages', 'minutes', 'referrers', 'devices', 'browsers', 'countries'])
    expect(readOrder('events')).toBeUndefined()
  })
})

test('bands of web vitals', () => {
  expect(['INP', 'LCP', 'CLS'].map((metric, index) => bandOf(metric as 'INP', [200, 2501, 0.3][index]!))).toEqual(['good', 'needs_improvements', 'poor'])
})

test('installation health says what is missing', () => {
  const arrived = { views: 10, leaves: 5, scrolls: 0, withoutSession: 0, vitals: 0, proxied: 0 }
  const failed = checksOf(1, arrived, []).filter(({ status }) => status === 'warning')
  expect(failed.map(({ id }) => id)).toEqual(['scroll', 'urls', 'proxy', 'vitals'])
  expect(failed.find(({ id }) => id === 'urls')?.action).toEqual({ label: 'Add domains', href: '/project/1/settings/web-analytics' })
  expect(checksOf(1, undefined, []).every(({ status }) => status === 'loading')).toBe(true)
})
