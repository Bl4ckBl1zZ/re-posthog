import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import { beforeEach, expect, test, vi } from 'vitest'

import { LOSS_TEXT } from '@/features/insights/loss'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { tileFilters } from './api'
import { Markdown } from './markdown'
import { dashboards } from './mock'
import { drawnQuery } from './names'

vi.setConfig({ testTimeout: 20_000 })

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

const heading = (name: string, level = 1) => screen.findByRole('heading', { level, name })
const PATCHED = '/api/projects/1/dashboards/1/'
const share = (world: World, key: string, password?: string) => {
  const state = dashboards(world)
  state.sharing.set(key, {
    enabled: true,
    access_token: 'abc',
    password_required: password !== undefined,
    share_passwords: [],
    settings: {},
  })
  if (password !== undefined) state.passwords.set('abc', password)
}

test('lists, searches and pins dashboards', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard')
  expect(await screen.findByRole('link', { name: /Shop overview/ })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Options of Marketing' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Pin' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/dashboards/2/')).toEqual([{ pinned: true }]))
  await user.type(screen.getByLabelText('Search dashboards'), 'sales')
  await waitFor(() => expect(screen.queryByRole('link', { name: /Marketing/ })).toBeNull())
  expect(router.state.location.search).toEqual({ search: 'sales' })
})

test('makes a dashboard from a template with the chosen event', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard')
  await user.click(await screen.findByRole('button', { name: 'New dashboard' }))
  await user.click(await screen.findByRole('radio', { name: 'Activation' }))
  const event = await screen.findByLabelText('Event: Sign-up')
  await user.clear(event)
  await user.type(event, 'signed up')
  await user.click(screen.getByRole('button', { name: 'Create dashboard' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard/1000'))
  expect(sent(world, 'POST', '/api/projects/1/dashboards/')[0]).toMatchObject({
    name: 'Activation',
    use_template: 't1',
    template_variables: { SIGN_UP: { kind: 'EventsNode', event: 'signed up' } },
  })
})

test('shows tiles with results, and texts', async () => {
  renderApp('/project/1/dashboard/1')
  await heading('Shop overview')
  expect(await heading('Daily visitors', 2)).toBeTruthy()
  const plans = await screen.findByRole('table', { name: 'Plans' })
  expect(within(plans).getByRole('cell', { name: '812' })).toBeTruthy()
  const link = screen.getByRole('link', { name: 'handbook' })
  expect(link.getAttribute('href')).toBe('https://example.com/handbook')
})

test('each number of an insight that lost a part says so', async () => {
  const lose = (world: World) => {
    for (const tile of dashboards(world).items.flatMap(({ tiles }) => tiles)) {
      if (tile.insight?.name === 'Plans') tile.insight = { ...tile.insight, import_loss: [] }
    }
  }
  for (const [address, prepare] of [
    ['/project/1/dashboard/1', lose],
    ['/project/1/home', lose],
    [
      '/shared/abc',
      (world: World) => {
        lose(world)
        world.signedIn = false
        share(world, 'dashboards/1')
      },
    ],
  ] as const) {
    renderApp(address, prepare)
    await screen.findByRole('table', { name: 'Plans' })
    expect(await screen.findAllByText(LOSS_TEXT)).toHaveLength(1)
    cleanup()
  }
})

test('filters of the address go to every tile and are saved only when asked', async () => {
  const filters = encodeURIComponent(JSON.stringify({ date_from: '-30d' }))
  const { user, world, router } = renderApp(`/project/1/dashboard/1?filters=${filters}`)
  await screen.findByRole('button', { name: 'Date range: Last 30 days' })
  await waitFor(() => {
    const queries = sent(world, 'POST', '/api/environments/1/query/')
    expect(queries).toHaveLength(3)
    for (const query of queries) expect(query.filters_override).toEqual({ date_from: '-30d' })
  })
  expect(sent(world, 'PATCH', PATCHED)).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Save for everybody' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ filters: { date_from: '-30d' }, variables: {} }]))
  await waitFor(() => expect(router.state.location.search).toEqual({}))
})

test('an insight that is opened from a dashboard has its numbers, until somebody wants its own', async () => {
  const filters = encodeURIComponent(JSON.stringify({ date_from: '-3d', date_to: null }))
  renderApp(`/project/1/dashboard/1?filters=${filters}`)
  const href = (await screen.findByRole('link', { name: 'Daily visitors' })).getAttribute('href')!
  cleanup()
  const { user, world, router } = renderApp(href.replace(/ins\d+/, 'insight1'))
  const own = await screen.findByRole('button', { name: 'Show the insight as it is saved' })
  const asked = () => sent(world, 'POST', '/api/environments/1/query/').at(-1) as { filters_override?: { date_from?: string } }
  await waitFor(() => expect(asked().filters_override?.date_from).toBe('-3d'))
  await user.click(own)
  await waitFor(() => expect(asked().filters_override).toBeUndefined())
  expect(router.state.location.search).not.toHaveProperty('dashboard')
}, 20_000)

test('a breakdown for all insights is chosen, saved in the format of PostHog and taken away', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Breakdown' }))
  await user.click(await screen.findByRole('button', { name: 'Add breakdown' }))
  await user.keyboard('$browser')
  await user.click(await screen.findByRole('option', { name: '$browser' }))
  const breakdown_filter = { breakdown: '$browser', breakdown_type: 'event' }
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').at(-1)?.filters_override).toEqual({ breakdown_filter }))
  await user.keyboard('{Escape}')
  await user.click(await screen.findByRole('button', { name: 'Save for everybody' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ filters: { breakdown_filter }, variables: {} }]))
  await user.click(await screen.findByRole('button', { name: 'Breakdown by $browser' }))
  await user.click(await screen.findByRole('button', { name: 'Remove breakdown by $browser' }))
  await user.keyboard('{Escape}')
  await screen.findByRole('button', { name: 'Breakdown' })
  await user.click(await screen.findByRole('button', { name: 'Save for everybody' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED).at(-1)).toEqual({ filters: {}, variables: {} }))
})

test('a variable changes the queries of all tiles', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('combobox', { name: 'Country' }))
  await user.click(await screen.findByRole('option', { name: 'FR' }))
  await waitFor(() => {
    const last = sent(world, 'POST', '/api/environments/1/query/').at(-1)
    expect(last?.variables_override).toEqual({ v1: { variableId: 'v1', code_name: 'country', value: 'FR' } })
  })
})

test('adds an insight and a text', async () => {
  const { user, world } = renderApp('/project/1/dashboard/2')
  await user.click(await screen.findByRole('button', { name: 'Add an insight' }))
  await user.click(await screen.findByRole('button', { name: 'Add Sign-ups' }))
  await screen.findByText('Added')
  await user.click(screen.getByRole('button', { name: 'Close' }))
  await user.click(await screen.findByRole('button', { name: 'Add' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Text' }))
  await user.type(await screen.findByLabelText('Text'), '# Goals')
  await user.click(screen.getByRole('button', { name: 'Add text' }))
  expect(await heading('Goals', 2)).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/dashboards/2/')).toEqual([
    { tiles: [{ insight: 14 }] },
    { tiles: [{ text: { body: '# Goals' } }] },
  ])
})

test('arranges tiles without a mouse and saves only what moved', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Arrange' }))
  await user.click(await screen.findByRole('button', { name: 'Options of Plans' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Wider' }))
  await user.click(screen.getByRole('button', { name: 'Save layout' }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', PATCHED)).toEqual([{ tiles: [{ id: 104, layouts: { sm: { x: 0, y: 6, w: 7, h: 4 } } }] }]),
  )
})

test('moves a tile, removes one and deletes the dashboard', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Options of Plans' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Move to another dashboard' }))
  await user.click(await screen.findByRole('combobox', { name: 'Dashboard' }))
  await user.click(await screen.findByRole('option', { name: 'Marketing' }))
  await user.click(screen.getByRole('button', { name: 'Move' }))
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Plans' })).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Options of Orders this week' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Remove from dashboard' }))
  await user.click(await screen.findByRole('button', { name: 'Remove' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ tiles: [{ id: 103, deleted: true }] }]))
  await user.click(await screen.findByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete dashboard' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard'))
  // The page of it is gone, and its way back still works.
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await screen.findByText('The dashboard is back')
  await screen.findByRole('link', { name: 'Shop overview' })
  expect(sent(world, 'PATCH', PATCHED).at(-1)).toEqual({ deleted: false })
})

test('a deleted dashboard is brought back from the list of the last day', async () => {
  const { user, world } = renderApp('/project/1/dashboard', (prepared) => {
    const state = dashboards(prepared)
    state.deleted = state.items.splice(1, 1).map((item) => ({ ...item, deleted_at: new Date().toISOString() }))
  })
  await screen.findByRole('link', { name: 'Shop overview' })
  expect(screen.queryByRole('link', { name: 'Marketing' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Recently deleted' }))
  await user.click(await screen.findByRole('button', { name: 'Bring back Marketing' }))
  await screen.findByText('Nothing was deleted')
  await user.click(screen.getByRole('button', { name: 'Close' }))
  await screen.findByRole('link', { name: 'Marketing' })
  expect(sent(world, 'PATCH', '/api/projects/1/dashboards/2/')).toEqual([{ deleted: false }])
})

test('shares with a link and warns before the last password goes', async () => {
  const { user } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Share' }))
  await user.click(await screen.findByRole('switch', { name: 'Share with a link' }))
  expect(await screen.findByText(/\/shared\/token\d+$/)).toBeTruthy()
  expect(screen.getByText(/<iframe src=".*\/embedded\/token/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Add password' }))
  await user.type(await screen.findByLabelText('Note'), 'Board')
  await user.click(screen.getByRole('button', { name: 'Add' }))
  expect(await screen.findByText('random-password')).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: 'Remove password Board' }))
  expect(await screen.findByText(/so nobody can open the link until you add another/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Remove password' }))
  // It stays shared and protected, so nobody can open it. Everyone comes in only on purpose.
  await screen.findByText(/Nobody can open the link now/)
  const protection = screen.getByRole('switch', { name: 'Ask for a password' })
  expect(protection.getAttribute('aria-checked')).toBe('true')
  await user.click(protection)
  await user.click(await screen.findByRole('button', { name: 'Let everyone in' }))
  await waitFor(() => expect(screen.getByRole('switch', { name: 'Ask for a password' }).getAttribute('aria-checked')).toBe('false'))
})

test('a link that lost its last password is closed, and says so', async () => {
  renderApp('/shared/abc', (prepared) => {
    prepared.signedIn = false
    share(prepared, 'dashboards/1', 'open sesame')
    dashboards(prepared).passwords.clear()
  })
  await heading('Nobody can open this link now')
  expect(screen.queryByLabelText('Password')).toBeNull()
})

test('a link looks as its settings say', async () => {
  renderApp('/shared/abc', (prepared) => {
    prepared.signedIn = false
    share(prepared, 'dashboards/1')
    dashboards(prepared).sharing.get('dashboards/1')!.settings = { theme: 'dark', whitelabel: true, noHeader: true }
  })
  expect((await heading('Shop overview')).closest('header')?.className).toBe('sr-only')
  await waitFor(() => expect(document.title).toBe('Shop overview'))
  expect(document.documentElement.dataset.theme).toBe('dark')
  cleanup()
  expect(document.documentElement.dataset.theme).toBeUndefined()
})

test('the settings of a link are saved in the format of PostHog', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1', (prepared) => {
    share(prepared, 'dashboards/1')
    dashboards(prepared).sharing.get('dashboards/1')!.settings = { hideExtraDetails: true }
  })
  await user.click(await screen.findByRole('button', { name: 'Share' }))
  await user.click(await screen.findByRole('switch', { name: 'Show the title' }))
  await waitFor(() => expect(dashboards(world).sharing.get('dashboards/1')?.settings).toEqual({ hideExtraDetails: true, noHeader: true }))
})

const QUICK = {
  id: '0195cccc-0000-7000-8000-000000000001',
  name: 'Plan',
  property_name: 'plan',
  type: 'manual-options' as const,
  options: [
    { id: 'o1', label: 'Paying', operator: 'exact', value: ['pro', 'team'] },
    { id: 'o2', label: 'No plan', operator: 'is_not_set', value: null },
  ],
  contexts: ['dashboards'],
}

test('a quick filter goes to every tile and the address, and is never saved', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard/1', (prepared) => {
    const state = dashboards(prepared)
    state.quickFilters = [QUICK]
    state.items[0]!.quick_filter_ids = [QUICK.id]
  })
  await user.click(await screen.findByRole('combobox', { name: 'Plan' }))
  await user.click(await screen.findByRole('option', { name: 'Paying' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ quick_filters: `${QUICK.id}:o1` }))
  await waitFor(() => {
    const [last] = sent(world, 'POST', '/api/environments/1/query/').slice(-1)
    expect(JSON.stringify(last)).toContain('"key":"plan"')
    expect(JSON.stringify(last)).toContain('["pro","team"]')
  })
  expect(screen.queryByRole('button', { name: /Save/ })).toBeNull()
  expect(sent(world, 'PATCH', PATCHED)).toEqual([])
})

test('a quick filter is put on a dashboard', async () => {
  const { user, world } = renderApp('/project/1/dashboard/2', (prepared) => void (dashboards(prepared).quickFilters = [QUICK]))
  await heading('Marketing')
  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Quick filters' }))
  await user.click(await screen.findByRole('checkbox', { name: /Plan/ }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/dashboards/2/')).toEqual([{ quick_filter_ids: [QUICK.id] }]))
  await screen.findByRole('combobox', { name: 'Plan' })
})

test('texts lose their background and tiles get a badge', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: /^Options of \*\*Shop/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Hide the background' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ tiles: [{ id: 101, transparent_background: true }] }]))
})

test('a shared dashboard opens without an account and asks for nothing else', async () => {
  const { world } = renderApp('/shared/abc', (prepared) => {
    prepared.signedIn = false
    share(prepared, 'dashboards/1')
  })
  await heading('Shop overview')
  await screen.findByRole('table', { name: 'Plans' })
  expect(screen.queryByRole('navigation')).toBeNull()
  expect(screen.queryByRole('link', { name: 'Daily visitors' })).toBeNull()
  for (const { path } of world.requests) expect(path).toMatch(/^\/api\/shared\/abc\//)
})

test('a link with a password shows nothing before it', async () => {
  const { user, world } = renderApp('/embedded/abc', (prepared) => {
    prepared.signedIn = false
    share(prepared, 'insights/ins13', 'open sesame')
  })
  const password = await screen.findByLabelText('Password')
  expect(screen.queryByText('Plans')).toBeNull()
  await user.type(password, 'wrong{Enter}')
  await screen.findByText('This password is not right.')
  expect(world.requests.some(({ path }) => path.includes('/tiles/'))).toBe(false)
  await user.clear(password)
  await user.type(password, 'open sesame{Enter}')
  expect(await screen.findByRole('table', { name: 'Plans' })).toBeTruthy()
})

test('a link that was switched off says so', async () => {
  renderApp('/shared/gone', (world) => void (world.signedIn = false))
  await heading('This link does not work')
})

test('the home page has the main dashboard and what was used last', async () => {
  const { user, world } = renderApp('/project/1/home')
  await heading('Home')
  await heading('Shop overview', 2)
  expect(screen.getByRole('link', { name: /Sign-ups/ })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Remove from this page' }))
  await screen.findByText(/Show on the home page/)
  expect(sent(world, 'PATCH', '/api/projects/1/home/')).toEqual([{ primary_dashboard: null }])
})

test('the command palette finds dashboards', async () => {
  const { user, router } = renderApp('/project/1/home')
  await heading('Home')
  await user.click(screen.getAllByRole('button', { name: /Search/ })[0]!)
  await user.type(await screen.findByRole('combobox', { name: /Search insights/ }), 'market')
  await user.click(await screen.findByRole('option', { name: 'Marketing' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard/2'))
})

test('addresses of PostHog and unknown dashboards', async () => {
  const { router } = renderApp('/project/1/dashboards/1')
  await heading('Shop overview')
  expect(router.state.location.pathname).toBe('/project/1/dashboard/1')
  await router.navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId: 1, dashboardId: 99 } })
  await screen.findByText('Page not found')
})

test('filters of a tile win, and can stand alone', () => {
  const dashboard = { date_from: '-7d', interval: 'day' }
  expect(tileFilters(dashboard, { date_from: '-1d', interval: null })).toEqual({ date_from: '-1d', interval: 'day' })
  expect(tileFilters(dashboard, { ignoreDashboardFilters: true, date_from: '-1d' })).toEqual({ date_from: '-1d' })
})

test('text tiles cannot run anything', () => {
  render(<Markdown text={'[x](javascript:alert(1)) <img src=x onerror=alert(1)> ![y](data:text/html,1)\n- **one**\n- two'} />)
  expect(screen.queryByRole('link')).toBeNull()
  expect(document.querySelector('img')).toBeNull()
  expect(screen.getAllByRole('listitem').map((item) => item.textContent)).toEqual(['one', 'two'])
})

test('an insight is drawn with the interval of its dashboard', () => {
  const query = { kind: 'InsightVizNode', source: { kind: 'TrendsQuery', interval: 'day' } }
  expect(drawnQuery(query, { interval: 'week', date_from: '-7d' })).toEqual({ ...query, source: { kind: 'TrendsQuery', interval: 'week' } })
  expect(drawnQuery(query, { interval: null })).toBe(query)
  const paths = { kind: 'PathsQuery' }
  expect(drawnQuery(paths, { interval: 'week' })).toBe(paths)
})

test('groups open and close, get names, and become tabs', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: /^Options of \*\*Shop/ }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'New group…' }))
  await user.type(await screen.findByLabelText('Name'), 'Sales')
  await user.click(screen.getByRole('button', { name: 'Add group' }))
  const section = await screen.findByRole('region', { name: 'Sales' })
  expect(within(section).getByRole('link', { name: 'handbook' })).toBeTruthy()
  await user.click(within(section).getByRole('button', { name: 'Sales' }))
  expect(within(section).queryByRole('link', { name: 'handbook' })).toBeNull()
  expect(within(section).getByText('1 tile')).toBeTruthy()

  await user.click(within(section).getByRole('button', { name: 'Options of group Sales' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Rename group' }))
  const name = await screen.findByLabelText('Name')
  await user.clear(name)
  await user.type(name, 'Shop')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByRole('region', { name: 'Shop' })

  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Show groups as tabs' }))
  expect((await screen.findAllByRole('tab')).map((tab) => tab.textContent)).toEqual(['Shop', 'Other tiles'])
  expect(screen.queryByRole('heading', { name: 'Daily visitors' })).toBeNull()
  await user.click(screen.getByRole('tab', { name: 'Other tiles' }))
  await heading('Daily visitors', 2)

  await user.click(screen.getByRole('tab', { name: 'Shop' }))
  await user.click(await screen.findByRole('button', { name: 'Options of group Shop' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Dissolve group' }))
  await waitFor(() => expect(screen.queryByRole('tab')).toBeNull())
  expect(dashboards(world).items[0]?.tiles[0]?.group_key).toBeNull()
})

test('buttons only lead to addresses that cannot run anything, and widgets say what they are', async () => {
  const { user } = renderApp('/project/1/dashboard/2', (world) => {
    const tile = { layouts: {}, color: null, text: null, insight: null }
    const [, marketing] = dashboards(world).items
    marketing?.tiles.push(
      { ...tile, id: 1, button_tile: { url: 'javascript:alert(1)', text: 'Bad' } },
      { ...tile, id: 2, button_tile: { url: '//example.com', text: 'Elsewhere' } },
      { ...tile, id: 3, widget: { widget_type: 'session_replay_list', name: '', description: '' } },
      { ...tile, id: 4, widget: { widget_type: 'constructor', name: '', description: '' } },
    )
  })
  expect((await screen.findByText('Bad')).closest('a')?.hasAttribute('href')).toBe(false)
  expect(screen.getByText('Elsewhere').closest('a')?.hasAttribute('href')).toBe(false)
  // Named like in PostHog if it has no name of its own.
  await heading('Recent recordings', 2)
  await heading('Widget', 2)
  expect(screen.getByText('This server cannot show this kind of widget. It is kept with its settings.')).toBeTruthy()

  await user.click(screen.getByRole('button', { name: 'Add' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Button' }))
  await user.type(await screen.findByLabelText('Text'), 'Shop')
  await user.type(screen.getByLabelText('Address'), 'https://example.com/shop')
  await user.click(screen.getByRole('button', { name: 'Add button' }))
  expect((await screen.findByRole('link', { name: 'Shop' })).getAttribute('href')).toBe('https://example.com/shop')
})

test('several dashboards are chosen and deleted, after a question about their insights', async () => {
  const { user, world } = renderApp('/project/1/dashboard')
  await user.click(await screen.findByRole('checkbox', { name: 'Select Marketing' }))
  const bar = screen.getByRole('group', { name: 'Selected dashboards' })
  expect(within(bar).getByText('1 dashboard selected')).toBeTruthy()
  // What a search hides is not deleted.
  const search = screen.getByRole('textbox', { name: 'Search dashboards' })
  await user.type(search, 'shop')
  await waitFor(() => expect(screen.queryByRole('group', { name: 'Selected dashboards' })).toBeNull())
  await user.clear(search)
  await user.click(await screen.findByRole('button', { name: 'Select all 2' }))
  await user.click(within(screen.getByRole('group', { name: 'Selected dashboards' })).getByRole('button', { name: 'Delete' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Delete 2 dashboards?' })
  expect(within(dialog).getByText('Shop overview, Marketing')).toBeTruthy()
  await user.click(within(dialog).getByRole('combobox', { name: 'Insights on them' }))
  await user.click(await screen.findByRole('option', { name: 'Delete insights that are on no other dashboard' }))
  // Somebody else is faster.
  dashboards(world).items = dashboards(world).items.filter(({ id }) => id !== 2)
  await user.click(within(dialog).getByRole('button', { name: 'Delete 2 dashboards' }))
  await screen.findByText('Dashboard deleted. 1 dashboard had already been deleted')
  await screen.findByText('No dashboards yet')
  expect(sent(world, 'POST', '/api/projects/1/dashboards/bulk_delete/')).toEqual([{ ids: [1, 2], delete_insights: true }])
})
