import { act, screen, waitFor, within } from '@testing-library/react'
import { beforeEach, describe, expect, test, vi } from 'vitest'

import type { QueryNode } from '@/api/query'
import { queryAnswers } from '@/testing/query'
import { renderApp } from '@/testing/render'
import type { World } from '@/testing/world'

import { presets } from './mock'
import { sessionsQuery } from './sessions'

beforeEach(() => {
  localStorage.clear()
  // Everything is in sight. The one of the test page never says so.
  class InSight {
    constructor(private readonly tell: IntersectionObserverCallback) {}
    observe(target: Element) {
      queueMicrotask(() => this.tell([{ isIntersecting: true, target } as unknown as IntersectionObserverEntry], this as never))
    }
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('IntersectionObserver', InSight)
})

/** Records the queries of one kind, and leaves the answers to the feature. */
function record(kind: string) {
  const seen: QueryNode[] = []
  const prepare = (world: World) => {
    queryAnswers(world).kinds[kind] = (query) => {
      seen.push(query)
      return undefined
    }
  }
  return { seen, prepare }
}

const nameOf = ({ tags }: QueryNode) => (tags as { name?: string } | undefined)?.name
const json = (value: unknown) => encodeURIComponent(JSON.stringify(value))
const google = { type: 'session', key: '$entry_referring_domain', operator: 'exact', value: ['www.google.com'] }

test('shows the numbers and the tiles', async () => {
  renderApp('/project/1/web')
  const visitors = await screen.findByRole('button', { name: /^Visitors 3,120/ })
  expect(visitors.getAttribute('aria-pressed')).toBe('true')
  expect(visitors.textContent).toContain('11%')
  expect(await screen.findByRole('link', { name: '17 online now' })).toBeTruthy()
  const paths = await screen.findByRole('table', { name: 'Paths' })
  expect(within(paths).getByRole('row', { name: /^\/pricing/ })).toBeTruthy()
  expect((await screen.findByRole('link', { name: 'Customize channel types' })).getAttribute('href')).toBe('/project/1/settings/web-analytics#channel-type')
  for (const name of ['Channels', 'Device types', 'Goals', 'Frustrating pages', 'Recordings', 'Errors']) {
    expect(await screen.findByRole('table', { name }), name).toBeTruthy()
  }
})

describe('a click on a value', () => {
  test('filters everything, opens the next tab, and Back undoes both', async () => {
    const { seen, prepare } = record('WebOverviewQuery')
    const { user, router } = renderApp('/project/1/web?sources=InitialReferringDomain', prepare)
    await user.click(await screen.findByRole('button', { name: 'www.google.com' }))
    await waitFor(() => expect(router.state.location.search).toMatchObject({ filters: [google], sources: 'InitialReferringURL' }))
    await waitFor(() => expect(seen.at(-1)?.properties).toEqual([google]))
    expect(seen.at(-1)).toMatchObject({ compareFilter: { compare: true }, doPathCleaning: true, filterTestAccounts: false })
    act(() => router.history.back())
    await waitFor(() => expect(router.state.location.search).toMatchObject({ sources: 'InitialReferringDomain' }))
    expect(router.state.location.search).not.toHaveProperty('filters.0')
  })

  test('that the page is filtered by takes it away and stays on the tab', async () => {
    const { user, router } = renderApp(`/project/1/web?sources=InitialReferringDomain&filters=${json([google])}`)
    const value = await screen.findByRole('button', { name: 'www.google.com' })
    expect(value.getAttribute('aria-pressed')).toBe('true')
    await user.click(value)
    await waitFor(() => expect(router.state.location.search).toEqual({ sources: 'InitialReferringDomain' }))
  })
})

test('a row leads to recordings and errors of the same people', async () => {
  renderApp('/project/1/web?from=-30d&device=Desktop')
  const paths = await screen.findByRole('table', { name: 'Paths' })
  const recordings = decodeURIComponent((await within(paths).findByRole('link', { name: 'View recordings: /pricing' })).getAttribute('href') ?? '')
  expect(recordings).toContain('/project/1/replay?')
  expect(recordings).toContain('from=-30d')
  expect(recordings).toContain('"key":"$pathname"')
  expect(recordings).toContain('"key":"$device_type"')
  expect(within(paths).getByRole('link', { name: 'View errors: /pricing' }).getAttribute('href')).toContain('/error_tracking?')
  const channels = await screen.findByRole('table', { name: 'Channels' })
  expect(within(channels).queryByRole('link', { name: /^View errors/ })).toBeNull()
})

test('the chart counts what is picked, by the chosen interval', async () => {
  const { seen, prepare } = record('TrendsQuery')
  const { user, router } = renderApp('/project/1/web?from=-24h&compare=year', prepare)
  await user.click(await screen.findByRole('button', { name: /^Sessions 4,210/ }))
  const charts = () => seen.filter((query) => nameOf(query) === 'chart')
  await waitFor(() => expect(charts().at(-1)?.series).toMatchObject([{ math: 'unique_session' }]))
  expect(charts().at(-1)).toMatchObject({ interval: 'hour', compareFilter: { compare: true, compare_to: '-1y' } })
  expect(router.state.location.search).toMatchObject({ chart: 'sessions' })
  await user.click(screen.getByRole('combobox', { name: 'Group by' }))
  await user.click(await screen.findByRole('option', { name: 'day' }))
  await waitFor(() => expect(charts().at(-1)).toMatchObject({ interval: 'day' }))
})

test('sorting is one for all tables and stands in the address', async () => {
  const { seen, prepare } = record('WebStatsTableQuery')
  const { user, router } = renderApp('/project/1/web', prepare)
  const paths = await screen.findByRole('table', { name: 'Paths' })
  await user.click(within(paths).getByRole('button', { name: 'Bounce rate' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sort: '-bounce_rate' }))
  for (const breakdownBy of ['Page', 'InitialChannelType', 'DeviceType']) {
    await waitFor(() => expect(seen).toContainEqual(expect.objectContaining({ breakdownBy, orderBy: ['BounceRate', 'DESC'] })))
  }
  await user.click(screen.getByRole('button', { name: 'Sorted by Bounce rate. Take it back' }))
  await waitFor(() => expect(router.state.location.search).not.toHaveProperty('sort'))
})

test('a conversion goal from the address changes the numbers and the charts', async () => {
  const { seen, prepare } = record('WebOverviewQuery')
  const { user } = renderApp(`/project/1/web?goal=${json({ actionId: 32, name: 'Signed up' })}&compare=none`, prepare)
  await user.click(await screen.findByRole('button', { name: /^Conversion rate/ }))
  expect(await screen.findByRole('region', { name: 'Conversion rate' })).toBeTruthy()
  expect(seen[0]).toMatchObject({ conversionGoal: { actionId: 32 } })
  expect(seen[0]).not.toHaveProperty('compareFilter')
})

test('devices can be shown as a graph', async () => {
  const { user, router } = renderApp('/project/1/web?devices=Browser')
  const tile = within(await screen.findByRole('region', { name: 'Browsers' }))
  await user.click(tile.getByRole('button', { name: 'Show as graph' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ graphs: 'devices' }))
  expect(await tile.findByRole('figure', { name: 'Browsers over time' })).toBeTruthy()
  expect(tile.queryByRole('table', { name: 'Browsers' })).toBeNull()
})

test('a large view has more rows, and its filters are those of the page', async () => {
  const { seen, prepare } = record('WebStatsTableQuery')
  const { user } = renderApp('/project/1/web', prepare)
  await user.click(await screen.findByRole('button', { name: 'Show more: Paths' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Paths' }))
  expect(await dialog.findByRole('table', { name: 'Paths' })).toBeTruthy()
  expect(seen).toContainEqual(expect.objectContaining({ breakdownBy: 'Page', limit: 50 }))
  await user.click(dialog.getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Paths' })).toBeNull())
})

describe('filters', () => {
  test('are remembered for the project', async () => {
    const first = renderApp('/project/1/web?from=-30d&device=Mobile')
    await screen.findByRole('button', { name: /^Visitors/ })
    await waitFor(() => expect(Object.values({ ...localStorage }).join()).toContain('-30d'))
    first.router.history.destroy()
    const { router } = renderApp('/project/1/web')
    await waitFor(() => expect(router.state.location.search).toMatchObject({ from: '-30d', device: 'Mobile' }))
  })

  test('of a saved set come with its link, and can be changed for all', async () => {
    const { user, router, world } = renderApp('/project/1/web?preset=phones')
    await waitFor(() => expect(router.state.location.search).toMatchObject({ from: '-30d', device: 'Mobile', preset: 'phones' }))
    act(() => void router.navigate({ to: '.', search: (before: object) => ({ ...before, from: '-90d' }) } as never))
    await user.click(await screen.findByRole('button', { name: /Phones.*modified/ }))
    await user.click(await screen.findByRole('button', { name: 'Update “Phones”' }))
    await waitFor(() => expect(presets(world)[0]?.filters).toEqual({ from: '-90d', device: 'Mobile' }))
  })

  test('are saved under a name', async () => {
    const { user, world, router } = renderApp('/project/1/web?from=-1d')
    await user.click(await screen.findByRole('button', { name: 'Presets' }))
    await user.click(await screen.findByRole('button', { name: 'Save current filters' }))
    const dialog = within(await screen.findByRole('dialog', { name: 'Save filter preset' }))
    await user.type(dialog.getByLabelText('Name'), 'Yesterday')
    await user.click(dialog.getByRole('button', { name: 'Save preset' }))
    await waitFor(() => expect(presets(world)[0]).toMatchObject({ name: 'Yesterday', filters: { from: '-1d' } }))
    await waitFor(() => expect(router.state.location.search).toMatchObject({ preset: 'preset2' }))
  })

  test('have the domains of the settings and one for devices', async () => {
    const { user, router } = renderApp('/project/1/web')
    await user.click(await screen.findByRole('button', { name: 'Domain: All domains' }))
    await user.click(await screen.findByRole('button', { name: 'shop.example.com' }))
    await waitFor(() => expect(router.state.location.search).toMatchObject({ domain: 'shop.example.com' }))
    await user.click(screen.getByRole('button', { name: 'Filters' }))
    // The table of devices has one as well.
    await user.click(within(await screen.findByRole('region', { name: 'Device filters' })).getByRole('button', { name: 'Desktop' }))
    await waitFor(() => expect(router.state.location.search).toMatchObject({ device: 'Desktop' }))
  })
})

describe('web vitals', () => {
  test('begin at p90, with the choice in the address', async () => {
    const { seen, prepare } = record('WebVitalsPathBreakdownQuery')
    const { user, router } = renderApp('/project/1/web/web-vitals', prepare)
    await waitFor(() => expect(seen.at(-1)).toMatchObject({ metric: 'INP', percentile: 'p90', thresholds: [200, 500] }))
    // INP, LCP, FCP, CLS: the mock gives them in this order.
    await user.click(await screen.findByRole('button', { name: /Cumulative Layout Shift.*Poor/ }))
    await user.click(screen.getByRole('button', { name: 'P75' }))
    await waitFor(() => expect(seen.at(-1)).toMatchObject({ metric: 'CLS', thresholds: [0.1, 0.25], percentile: 'p75' }))
    expect(router.state.location.search).toMatchObject({ metric: 'CLS', percentile: 'p75' })
  })

  test('a click on a path filters by it', async () => {
    const { user, router } = renderApp('/project/1/web/web-vitals')
    await user.click(await screen.findByRole('button', { name: '/pricing' }))
    await waitFor(() =>
      expect(router.state.location.search).toMatchObject({ filters: [{ key: '$pathname', operator: 'is_cleaned_path_exact', value: '/pricing' }] }),
    )
  })
})

test('a page report is about one page', async () => {
  const { seen, prepare } = record('WebStatsTableQuery')
  const { user, router } = renderApp('/project/1/web/page-reports', prepare)
  expect(await screen.findByRole('heading', { name: 'Select a page to analyze' })).toBeTruthy()
  await user.click(screen.getByRole('combobox', { name: 'Page' }))
  await user.click(await screen.findByRole('option', { name: /^example\.com\/pricing/ }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ url: 'example.com/pricing' }))
  for (const name of ['Trends over time', 'Entry paths', 'Exit paths', 'UTM terms', 'Cities', 'Top events']) {
    // The tile, and the table in it.
    expect((await screen.findAllByRole('region', { name })).length, name).toBeGreaterThan(0)
  }
  await waitFor(() => expect(seen.some(({ breakdownBy }) => breakdownBy === 'City')).toBe(true))
  expect(seen.at(-1)?.properties).toEqual([
    { type: 'event', key: '$host', operator: 'exact', value: ['example.com'] },
    { type: 'event', key: '$pathname', operator: 'is_cleaned_path_exact', value: '/pricing' },
  ])
})

describe('live', () => {
  /** Takes the stream over: the test sends the events. */
  const takeStream = (app: ReturnType<typeof renderApp>) => {
    const encoder = new TextEncoder()
    const streams: { signal: AbortSignal; send: (value: object) => void }[] = []
    const server = globalThis.fetch as (request: Request) => Promise<Response>
    vi.stubGlobal('fetch', (request: Request) => {
      if (!new URL(request.url).pathname.endsWith('/live_events/')) return server(request)
      let out: ReadableStreamDefaultController<Uint8Array> | undefined
      const body = new ReadableStream<Uint8Array>({ start: (controller) => void (out = controller) })
      streams.push({ signal: request.signal, send: (value) => out?.enqueue(encoder.encode(`data: ${JSON.stringify(value)}\n\n`)) })
      return Promise.resolve(new Response(body))
    })
    return { ...app, streams }
  }
  const stat = async (name: string) => (await screen.findByRole('group', { name })).textContent

  test('adds events as they arrive', async () => {
    const { streams } = takeStream(renderApp('/project/1/web/live?device=Desktop'))
    await waitFor(() => expect(streams).toHaveLength(1))
    await waitFor(async () => expect(await stat('Pageviews')).toContain('40'))
    const event = { uuid: 'new', event: '$pageview', distinct_id: 'somebody', timestamp: new Date().toISOString() }
    act(() => {
      streams[0]?.send({ ...event, properties: { $device_type: 'Desktop', $pathname: '/fresh', $current_url: 'https://example.com/fresh' } })
      // The page is filtered by desktops.
      streams[0]?.send({ ...event, uuid: 'other', properties: { $device_type: 'Mobile', $pathname: '/hidden' } })
    })
    const events = await screen.findByRole('table', { name: 'Live events' })
    expect(await within(events).findByText('https://example.com/fresh', undefined, { timeout: 4000 })).toBeTruthy()
    await waitFor(async () => expect(await stat('Pageviews')).toContain('41'))
    expect(screen.queryByText('/hidden')).toBeNull()
  })

  test('asks the server when only it knows the filters', async () => {
    const filters = [{ type: 'person', key: 'email', operator: 'exact', value: ['ann@example.com'] }]
    const { streams } = takeStream(renderApp(`/project/1/web/live?filters=${json(filters)}`))
    expect(await screen.findByText(/every 30 seconds instead/)).toBeTruthy()
    await waitFor(async () => expect(await stat('Pageviews')).toContain('40'))
    expect(streams).toHaveLength(0)
  })

  test('cards can be moved, and stay there', async () => {
    const { user } = renderApp('/project/1/web/live')
    await user.click(await screen.findByRole('button', { name: 'Edit layout' }))
    await user.click(screen.getByRole('button', { name: 'Move Devices back' }))
    const titles = () => screen.getAllByRole('heading', { level: 2 }).map(({ textContent }) => textContent)
    expect(titles().indexOf('Devices')).toBeLessThan(titles().indexOf('Top referrers (last 30 minutes)'))
    expect(Object.values({ ...localStorage }).join()).toContain('["minutes","pages","devices"')
    await user.click(screen.getByRole('button', { name: 'Reset layout' }))
    expect(titles().indexOf('Devices')).toBeGreaterThan(titles().indexOf('Top referrers (last 30 minutes)'))
    await user.click(screen.getByRole('button', { name: 'Done' }))
    expect(screen.queryByRole('button', { name: 'Reset layout' })).toBeNull()
  })
})

test('installation health says what to do', async () => {
  renderApp('/project/1/web/health')
  expect(await screen.findByText('6 of 7 checks passed')).toBeTruthy()
  const events = within(screen.getByRole('region', { name: 'Event tracking' }))
  expect(events.getByText('3/4 passed')).toBeTruthy()
  expect(events.getAllByRole('link', { name: 'View installation guide' })[0]?.getAttribute('href')).toBe('/project/1/settings/install')
  // Nothing is wrong there, so it is closed.
  expect(screen.getByRole('button', { name: /^Performance/ }).getAttribute('aria-expanded')).toBe('false')
})

test('lists sessions with the filters of the page', async () => {
  const { seen, prepare } = record('HogQLQuery')
  const filters = [{ type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }]
  renderApp(`/project/1/web/sessions?filters=${json(filters)}`, prepare)
  const sessions = await screen.findByRole('table', { name: 'Sessions' })
  const first = await within(sessions).findByRole('row', { name: /example\.com\/pricing.*Organic Search.*4.*No/ })
  expect(within(first).getAllByRole('link')[0]?.getAttribute('href')).toBe('/project/1/activity/sessions/0197c5a0-0000-7000-8000-000000000001')
  expect((await within(first).findByRole('button', { name: 'ada@example.com' })).getAttribute('href')).toContain('/persons/00000001-')
  expect(within(first).getByRole('button', { name: /View recording/ })).toBeTruthy()
  expect(within(sessions).getByRole('button', { name: 'visitor-2' })).toBeTruthy()
  const query = seen.find((one) => nameOf(one) === 'sessions')
  expect(query?.query).toContain('session_id IN (SELECT $session_id FROM events')
  expect(query?.filters).toMatchObject({ properties: filters, dateRange: { date_from: '-7d' } })
})

test('a page of sessions begins behind the last one', () => {
  const query = sessionsQuery({}, { start: '2026-01-01T00:00:00Z', id: "a'b" })
  expect(query.query).not.toContain('SELECT $session_id FROM events')
  expect(query.query).not.toContain("a'b")
  expect(query).toMatchObject({ values: { start: '2026-01-01T00:00:00Z', id: "a'b" } })
})

test('groups sessions by what is ticked', async () => {
  const { seen, prepare } = record('SessionAttributionExplorerQuery')
  const { user } = renderApp('/project/1/web/session-attribution-explorer', prepare)
  expect(await screen.findByRole('cell', { name: 'Organic Search' })).toBeTruthy()
  await user.click(screen.getByRole('checkbox', { name: 'UTM source' }))
  await waitFor(() => expect(seen.at(-1)?.groupBy).toEqual(['ChannelType', 'Source']))
})
