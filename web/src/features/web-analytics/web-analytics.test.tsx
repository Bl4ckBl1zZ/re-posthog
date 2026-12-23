import { screen, waitFor, within } from '@testing-library/react'
import { beforeEach, describe, expect, test, vi } from 'vitest'

import type { QueryNode } from '@/api/query'
import { queryAnswers } from '@/testing/query'
import { renderApp } from '@/testing/render'
import type { World } from '@/testing/world'

import { intervalOf } from './api'
import { showValue } from './breakdowns'
import { sessionsQuery } from './sessions'

beforeEach(() => {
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

const range = (date_from: string, date_to: string | null = null) => ({ date_from, date_to })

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

describe('periods', () => {
  test('are short for short ranges', () => {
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
  })
})

test('values are shown as people read them', () => {
  expect(showValue('Country', 'DE')).toBe('Germany')
  expect(showValue('Country', null)).toBe('(not set)')
  expect(showValue('City', ['US', null])).toBe('(not set), United States')
  expect(showValue('Timezone', -5.5)).toBe('UTC−05:30')
  expect(showValue('Viewport', [1440, 900])).toBe('1440 × 900')
  expect(showValue('InitialUTMSourceMediumCampaign', 'referrer:a.com / (none) / (none)')).toBe('a.com / (none) / (none)')
})

test('shows the numbers and the panels', async () => {
  renderApp('/project/1/web')
  const visitors = await screen.findByRole('button', { name: /^Visitors 3,120/ })
  expect(visitors.getAttribute('aria-pressed')).toBe('true')
  expect(visitors.textContent).toContain('11%')
  expect(await screen.findByRole('link', { name: '17 online now' })).toBeTruthy()
  const pages = await screen.findByRole('table', { name: 'Pages' })
  expect(within(pages).getByRole('row', { name: /^\/pricing/ })).toBeTruthy()
  expect(await screen.findByRole('table', { name: 'Channels' })).toBeTruthy()
  expect(await screen.findByRole('table', { name: 'Goals' })).toBeTruthy()
})

test('a click on a value filters everything', async () => {
  const { seen, prepare } = record('WebOverviewQuery')
  const { user, router } = renderApp('/project/1/web?sources=InitialReferringDomain', prepare)
  await user.click(await screen.findByRole('button', { name: 'www.google.com' }))
  const filter = { type: 'session', key: '$entry_referring_domain', operator: 'exact', value: ['www.google.com'] }
  await waitFor(() => expect(router.state.location.search).toMatchObject({ filters: [filter] }))
  await waitFor(() => expect(seen.at(-1)?.properties).toEqual([filter]))
  expect(seen.at(-1)).toMatchObject({ compareFilter: { compare: true }, doPathCleaning: true, filterTestAccounts: false })
})

test('the chart counts what is picked', async () => {
  const { seen, prepare } = record('TrendsQuery')
  const { user } = renderApp('/project/1/web?from=-24h&compare=year', prepare)
  await user.click(await screen.findByRole('button', { name: /^Sessions/ }))
  await waitFor(() => expect(seen.at(-1)?.series).toMatchObject([{ math: 'unique_session' }]))
  expect(seen.at(-1)).toMatchObject({ interval: 'hour', compareFilter: { compare: true, compare_to: '-1y' } })
})

test('sorting asks the server', async () => {
  const { seen, prepare } = record('WebStatsTableQuery')
  const { user } = renderApp('/project/1/web', prepare)
  const pages = await screen.findByRole('table', { name: 'Pages' })
  await user.click(within(pages).getByRole('button', { name: 'Bounce rate' }))
  await waitFor(() =>
    expect(seen.at(-1)).toMatchObject({ breakdownBy: 'Page', orderBy: ['BounceRate', 'DESC'], includeAvgTimeOnPage: true }),
  )
})

test('a conversion goal from the address changes the numbers', async () => {
  const { seen, prepare } = record('WebOverviewQuery')
  const goal = encodeURIComponent(JSON.stringify({ actionId: 32, name: 'Signed up' }))
  renderApp(`/project/1/web?goal=${goal}&compare=none`, prepare)
  expect(await screen.findByText('Converted visitors')).toBeTruthy()
  expect(seen[0]).toMatchObject({ conversionGoal: { actionId: 32 } })
  expect(seen[0]).not.toHaveProperty('compareFilter')
})

test('shows web vitals with their limits', async () => {
  const { seen, prepare } = record('WebVitalsPathBreakdownQuery')
  const { user } = renderApp('/project/1/web/web-vitals', prepare)
  const shift = await screen.findByRole('button', { name: /Cumulative Layout Shift 0\.31 Poor/ })
  await user.click(shift)
  await waitFor(() => expect(seen.at(-1)).toMatchObject({ metric: 'CLS', thresholds: [0.1, 0.25], percentile: 'p75' }))
})

test('shows who is there now', async () => {
  renderApp('/project/1/web/live')
  expect(await screen.findByText(/17 online in the last 5 minutes/)).toBeTruthy()
  const countries = await screen.findByRole('table', { name: 'Countries' })
  expect(await within(countries).findByRole('cell', { name: 'Germany' })).toBeTruthy()
})

test('lists sessions with the filters of the page', async () => {
  const { seen, prepare } = record('HogQLQuery')
  const filters = [{ type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }]
  renderApp(`/project/1/web/sessions?filters=${encodeURIComponent(JSON.stringify(filters))}`, prepare)
  const sessions = await screen.findByRole('table', { name: 'Sessions' })
  const first = await within(sessions).findByRole('row', { name: /ann@example\.com.*example\.com\/pricing.*Organic Search.*4.*No/ })
  expect(within(first).getByRole('link', { name: 'ann@example.com' }).getAttribute('href')).toContain('/persons/00000001-')
  expect(within(sessions).getByRole('link', { name: 'Anonymous 00000002' })).toBeTruthy()
  const query = seen.find(({ tags }) => (tags as { name?: string }).name === 'sessions')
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
