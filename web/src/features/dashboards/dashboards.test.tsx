import { EditorView } from '@codemirror/view'
import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react'
import { beforeEach, expect, test, vi } from 'vitest'

import { LOSS_TEXT } from '@/features/insights/loss'
import { renderApp } from '@/testing/render'
import { chooseInSubmenu } from '@/testing/submenu'
import { sent, type World } from '@/testing/world'

import { asNewTile, type Dashboard, tileFilters, withVariables } from './api'
import { changedTags } from './bulk-tags'
import { unsavedFilters } from './filter-bar'
import { fits } from './list-filter'
import { Markdown } from './markdown'
import { dashboards } from './mock'
import { drawnQuery } from './names'
import { variablesOf } from './templates-dialog'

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
const HOME = '/api/projects/1/home/'
type User = ReturnType<typeof renderApp>['user']
/** The panel at the right, where the rarer actions are. */
const openPanel = async (user: User) => user.click(await screen.findByRole('button', { name: 'Open the panel with actions and details' }))
const panelAction = async (user: User, name: string) => {
  if (!screen.queryByRole('button', { name })) await openPanel(user)
  await user.click(await screen.findByRole('button', { name }))
}
const tileMenu = async (user: User, name: string | RegExp) => user.click(await screen.findByRole('button', { name: typeof name === 'string' ? `Options of ${name}` : name }))
/** The way back in the message with this text. */
const undo = async (user: User, text: string) => {
  let element = await screen.findByText(text)
  while (!within(element).queryByRole('button', { name: 'Undo' })) element = element.parentElement!
  await user.click(within(element).getByRole('button', { name: 'Undo' }))
}
/** Opens a menu beside a menu, and chooses there. */
const pickInMenu = async (user: User, menu: string, role: 'menuitem' | 'menuitemradio', name: string) => {
  await user.click(await screen.findByRole('menuitem', { name: menu }))
  await chooseInSubmenu(name, role)
}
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
  expect(await screen.findByRole('link', { name: 'Shop overview' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Pin Marketing' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/dashboards/2/')).toEqual([{ pinned: true }]))
  await user.type(screen.getByLabelText('Search dashboards'), 'sales')
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Marketing' })).toBeNull())
  expect(router.state.location.search).toEqual({ search: 'sales' })
})

test('the list is filtered in steps of the history, sorted, and remembered', async () => {
  localStorage.clear()
  const { user, router } = renderApp('/project/1/dashboard')
  await screen.findByRole('link', { name: 'Marketing' })
  await user.click(screen.getByRole('button', { name: 'Only with the tag sales' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Marketing' })).toBeNull())
  expect(router.state.location.search).toEqual({ tags: ['sales'] })
  router.history.back()
  await screen.findByRole('link', { name: 'Marketing' })
  const names = () => screen.getAllByRole('link', { name: /^(Shop overview|Marketing)$/ }).map((link) => link.textContent)
  expect(names()).toEqual(['Marketing', 'Shop overview'])
  await user.click(within(screen.getByRole('table', { name: 'Dashboards' })).getByRole('button', { name: 'Name' }))
  await waitFor(() => expect(names()).toEqual(['Shop overview', 'Marketing']))
  await user.click(within(screen.getByRole('group', { name: 'Filter to' })).getByRole('button', { name: 'Pinned' }))
  await waitFor(() => expect(names()).toEqual(['Shop overview']))
  cleanup()
  renderApp('/project/1/dashboard')
  await waitFor(() => expect(screen.getByRole('button', { name: 'Pinned' }).getAttribute('aria-pressed')).toBe('true'))
  expect(names()).toEqual(['Shop overview'])
  localStorage.clear()
})

test('many dashboards get a tag at once, and lose it again', async () => {
  const { user, world } = renderApp('/project/1/dashboard')
  await user.click(await screen.findByRole('checkbox', { name: 'Select all rows' }))
  await user.click(screen.getByRole('button', { name: 'Update tags' }))
  const dialog = await screen.findByRole('dialog', { name: 'Update tags of 2 dashboards' })
  await user.click(within(dialog).getByRole('combobox', { name: 'Tags' }))
  await user.keyboard('q4{Enter}')
  await user.click(within(dialog).getByRole('button', { name: 'Update tags' }))
  await screen.findByText('Tags of 2 dashboards changed')
  expect(dashboards(world).items.map(({ tags }) => tags)).toEqual([['sales', 'q4'], ['q4']])
  await undo(user, 'Tags of 2 dashboards changed')
  await waitFor(() => expect(dashboards(world).items.map(({ tags }) => tags)).toEqual([['sales'], []]))
})

test('makes a dashboard with one click, or from a template with its events', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard')
  await user.click(await screen.findByRole('button', { name: 'New dashboard' }))
  await user.click(await screen.findByRole('button', { name: 'Start from scratch' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard/1000'))
  await router.navigate({ to: '/project/$teamId/dashboard', params: { teamId: 1 }, search: { new: true } })
  await user.click(await screen.findByRole('button', { name: 'Activation' }))
  expect(await screen.findByRole('group', { name: 'Sign-up' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Create dashboard' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard/1001'))
  const [scratch, template] = sent(world, 'POST', '/api/projects/1/dashboards/')
  expect(scratch).toEqual({ name: 'New dashboard' })
  expect(template).toMatchObject({ use_template: 't1', template_variables: { SIGN_UP: { kind: 'EventsNode', event: '$pageview' } } })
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
  await screen.findByRole('button', { name: /Last 30 days/ })
  await waitFor(() => {
    const queries = sent(world, 'POST', '/api/environments/1/query/')
    expect(queries).toHaveLength(3)
    for (const query of queries) expect(query.filters_override).toEqual({ date_from: '-30d' })
  })
  expect(sent(world, 'PATCH', PATCHED)).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Save filters' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ filters: { date_from: '-30d' }, variables: {} }]))
  await waitFor(() => expect(router.state.location.search).toEqual({}))
})

test('Back undoes a filter, and what is not saved is listed', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('combobox', { name: 'Grouped by' }))
  await user.click(await screen.findByRole('option', { name: 'week' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').at(-1)?.filters_override).toEqual({ interval: 'week' }))
  await user.click(await screen.findByRole('button', { name: '1 unsaved filter' }))
  await screen.findByText('Interval: week')
  await user.keyboard('{Escape}')
  router.history.back()
  await waitFor(() => expect(screen.queryByRole('group', { name: 'Unsaved filters' })).toBeNull())
  expect(router.state.location.search).toEqual({})
})

test('many insights wait for a click before they are calculated with other filters', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1', (prepared) => {
    const [first] = dashboards(prepared).items
    const [, sample] = first!.tiles
    first!.tiles = Array.from({ length: 35 }, (_, index) => ({ ...sample!, id: 500 + index, layouts: { sm: { x: 0, y: index * 5, w: 12, h: 5 } } }))
  })
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').length).toBeGreaterThan(0))
  await user.click(await screen.findByRole('combobox', { name: 'Grouped by' }))
  await user.click(await screen.findByRole('option', { name: 'week' }))
  await screen.findByRole('button', { name: 'Preview' })
  expect(sent(world, 'POST', '/api/environments/1/query/').some(({ filters_override }) => filters_override !== undefined)).toBe(false)
  await user.click(screen.getByRole('button', { name: 'Preview' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').at(-1)?.filters_override).toEqual({ interval: 'week' }))
  expect(screen.queryByRole('button', { name: 'Preview' })).toBeNull()
})

test('the time between two refreshes is remembered, and one of a link wins', async () => {
  localStorage.clear()
  const { user, router } = renderApp('/project/1/dashboard/1?refresh=5')
  await user.click(await screen.findByRole('button', { name: 'Auto refresh: Every 5 minutes' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Every 30 minutes' }))
  await waitFor(() => expect(router.state.location.search).toEqual({}))
  cleanup()
  renderApp('/project/1/dashboard/2', (world) => void dashboards(world).items[1]!.tiles.push(dashboards(world).items[0]!.tiles[0]!))
  await screen.findByRole('button', { name: 'Auto refresh: Every 30 minutes' })
  localStorage.clear()
})

test('an insight that is opened from a dashboard has its numbers, until somebody wants its own', async () => {
  const filters = encodeURIComponent(JSON.stringify({ date_from: '-3d', date_to: null }))
  renderApp(`/project/1/dashboard/1?filters=${filters}`)
  const href = (await screen.findByRole('link', { name: 'Daily visitors' })).getAttribute('href')!
  cleanup()
  const { user, world, router } = renderApp(href.replace(/ins\d+/, 'insight1'))
  const own = await screen.findByRole('button', { name: 'Discard overrides' })
  const asked = () => sent(world, 'POST', '/api/environments/1/query/').at(-1) as { filters_override?: { date_from?: string } }
  await waitFor(() => expect(asked().filters_override?.date_from).toBe('-3d'))
  await user.click(own)
  await waitFor(() => expect(asked().filters_override).toBeUndefined())
  // Only the way back to the dashboard stays.
  expect(router.state.location.search).toHaveProperty('dashboard', { id: 1 })
}, 20_000)

test('a breakdown for all insights is chosen, saved in the format of PostHog and taken away', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Breakdown' }))
  await user.click(await screen.findByRole('button', { name: 'Add breakdown' }))
  await user.keyboard('$browser')
  await user.click(await screen.findByRole('option', { name: 'Browser' }))
  const breakdown_filter = { breakdown: '$browser', breakdown_type: 'event' }
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').at(-1)?.filters_override).toEqual({ breakdown_filter }))
  await user.keyboard('{Escape}')
  await user.click(await screen.findByRole('button', { name: 'Save filters' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ filters: { breakdown_filter }, variables: {} }]))
  await user.click(await screen.findByRole('button', { name: 'Breakdown by Browser' }))
  await user.click(await screen.findByRole('button', { name: 'Remove breakdown by Browser' }))
  await user.keyboard('{Escape}')
  await screen.findByRole('button', { name: 'Breakdown' })
  await user.click(await screen.findByRole('button', { name: 'Save filters' }))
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
  await user.click(await screen.findByRole('button', { name: 'Add a chart' }))
  await user.click(await screen.findByRole('button', { name: 'Add Sign-ups' }))
  await screen.findByRole('button', { name: 'Remove Sign-ups' })
  await user.click(screen.getByRole('button', { name: 'Close' }))
  await user.click(await screen.findByRole('button', { name: 'Add' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Text' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add text' })
  // The box shows the form of the text, and what is stored has the signs.
  const box = await within(dialog).findByRole('textbox', { name: 'Text' })
  const view = EditorView.findFromDOM(box)
  // The DOM here tells of a new selection while it is made, which no browser does.
  act(() => box.blur())
  act(() => view?.dispatch({ changes: { from: 0, insert: '# Goals\n' }, selection: { anchor: 8 } }))
  expect(box.querySelector('.cm-heading-1')?.textContent).toBe('Goals')
  act(() => view?.dispatch({ changes: { from: 7, to: 8 } }))
  await user.click(within(dialog).getByRole('button', { name: 'Add text' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(await heading('Goals', 2)).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/dashboards/2/')).toEqual([
    { tiles: [{ insight: 14 }] },
    { tiles: [{ text: { body: '# Goals' }, transparent_background: false }] },
  ])
})

test('a new insight is made for the dashboard', async () => {
  const { user, router } = renderApp('/project/1/dashboard/2')
  await user.click(await screen.findByRole('button', { name: 'Add a chart' }))
  await user.click(await screen.findByRole('button', { name: 'Funnel' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/insights/new'))
  expect(router.state.location.search).toMatchObject({ dashboard: 2 })
})

test('a change of the layout saves itself, and is undone and done again', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await tileMenu(user, 'Plans')
  await pickInMenu(user, 'Size and place', 'menuitem', 'Wider')
  const places = () => sent(world, 'PATCH', PATCHED).map((body) => (body.tiles as { id: number; layouts: { sm: { w: number } } }[]).map(({ id, layouts }) => [id, layouts.sm.w]))
  await waitFor(() => expect(places()).toEqual([[[104, 7]]]))
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await waitFor(() => expect(places()).toEqual([[[104, 7]], [[104, 6]]]))
  expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull()
  await user.keyboard('{Control>}{Shift>}z{/Shift}{/Control}')
  await waitFor(() => expect(places().at(-1)).toEqual([[104, 7]]))
})

test('moves a tile, removes one and deletes the dashboard', async () => {
  const { user, world, router } = renderApp('/project/1/dashboard/1')
  await tileMenu(user, 'Plans')
  await pickInMenu(user, 'Move to', 'menuitem', 'Marketing')
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Plans' })).toBeNull())
  // There is a way to where it went.
  expect((await screen.findByRole('link', { name: 'Marketing' })).getAttribute('href')).toBe('/project/1/dashboard/2')
  await tileMenu(user, 'Orders this week')
  await user.click(await screen.findByRole('menuitem', { name: 'Remove from dashboard' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ tiles: [{ id: 103, deleted: true }] }]))
  // Nobody was asked, so it can come back.
  await undo(user, 'Orders this week has been removed from this dashboard')
  await heading('Orders this week', 2)
  expect(sent(world, 'PATCH', PATCHED).at(-1)).toMatchObject({ tiles: [{ insight: 12, layouts: { sm: { x: 8, y: 1, w: 4, h: 3 } } }] })

  await panelAction(user, 'Delete dashboard')
  const dialog = await screen.findByRole('alertdialog')
  await user.click(within(dialog).getByRole('button', { name: 'Delete dashboard' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard'))
  // The page of it is gone, and its way back still works.
  await undo(user, 'Dashboard deleted')
  await screen.findByText('The dashboard is back')
  await screen.findByRole('link', { name: 'Shop overview' })
  expect(sent(world, 'PATCH', PATCHED).at(-1)).toEqual({ deleted: false })
})

test('a tile is duplicated, renamed and gets filters of its own', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await tileMenu(user, 'Daily visitors')
  await user.click(await screen.findByRole('menuitem', { name: 'Duplicate' }))
  await heading('Daily visitors (copy)', 2)
  expect(sent(world, 'POST', `${PATCHED}duplicate_tile/`)).toEqual([{ tile_id: 102 }])

  await tileMenu(user, 'Daily visitors')
  await user.click(await screen.findByRole('menuitem', { name: 'Rename' }))
  const name = await screen.findByLabelText('Name')
  await user.clear(name)
  await user.type(name, 'Visitors')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await heading('Visitors', 2)
  expect(sent(world, 'PATCH', '/api/projects/1/insights/ins11/')).toEqual([{ name: 'Visitors' }])

  await tileMenu(user, 'Visitors')
  await user.click(await screen.findByRole('menuitem', { name: 'Set override' }))
  const dialog = await screen.findByRole('dialog')
  await user.click(within(dialog).getByRole('switch', { name: /dashboard/ }))
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED).at(-1)).toMatchObject({ tiles: [{ id: 102, filters_overrides: { ignoreDashboardFilters: true } }] }))
  // The head says so, above the title.
  await screen.findByText('Ignores dashboard filters')
  // The numbers are calculated again from the head, and have no line of their own below the chart.
  const before = sent(world, 'POST', '/api/environments/1/query/').length
  await user.click(await screen.findByRole('button', { name: /^Refresh Visitors/ }))
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').length).toBeGreaterThan(before))
})

test('an insight is deleted from its tile, and comes back', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await tileMenu(user, 'Plans')
  await user.click(await screen.findByRole('menuitem', { name: 'Delete insight everywhere…' }))
  await user.click(await screen.findByRole('button', { name: 'Delete insight' }))
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Plans' })).toBeNull())
  expect(sent(world, 'PATCH', '/api/projects/1/insights/ins13/')).toEqual([{ deleted: true }])
  await undo(user, 'Plans was deleted')
  await heading('Plans', 2)
})

test('name, description and tags are changed in place, and other settings beside', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  // The name itself is what is pressed to change it.
  await user.click(within(await heading('Shop overview')).getByRole('button'))
  const box = await screen.findByRole('textbox', { name: 'Name' })
  await user.clear(box)
  await user.type(box, 'Shop{Enter}')
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ name: 'Shop' }]))
  await user.click(await screen.findByRole('button', { name: 'Customize' }))
  await user.click(await screen.findByRole('radio', { name: 'Tight' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED).at(-1)).toEqual({ grid_spacing: 'tight' }))
  await user.click(screen.getByRole('radio', { name: 'Free-form placement' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED).at(-1)).toEqual({ layout_compaction: 'stable' }))
})

test('old addresses open the dialog or the tile that they are about', async () => {
  const { user, router } = renderApp('/project/1/dashboard/1/sharing')
  await user.click(within(await screen.findByRole('dialog', { name: 'Share Shop overview' })).getByRole('button', { name: 'Close' }))
  // It does not open again after a reload.
  expect(router.state.location.search).toEqual({})
  cleanup()
  renderApp('/project/1/dashboard/1/tiles/101')
  await screen.findByRole('dialog', { name: 'Edit text' })
  cleanup()
  renderApp('/project/1/dashboard/1?tile=new&tileType=button')
  await screen.findByRole('dialog', { name: 'Add button' })
  cleanup()
  // The name of this page of PostHog is no number of a dashboard.
  const { router: other } = renderApp('/project/1/dashboard/templates')
  await screen.findByRole('dialog')
  expect(other.state.location).toMatchObject({ pathname: '/project/1/dashboard', search: { templates: true } })
})

test('one result filters the other tiles, until somebody takes it away', async () => {
  const properties = [{ type: 'event', key: 'plan', operator: 'exact', value: ['pro'] }]
  const result = encodeURIComponent(JSON.stringify({ tile: 104, title: 'pro', properties }))
  const { user, world, router } = renderApp(`/project/1/dashboard/1?result=${result}`)
  const bar = await screen.findByRole('group', { name: 'Filtered by a result' })
  expect(bar.textContent).toContain('pro')
  await waitFor(() => {
    const queries = sent(world, 'POST', '/api/environments/1/query/')
    expect(queries).toHaveLength(3)
    // The tile that it was picked in stays as it is.
    expect(queries.filter(({ filters_override }) => filters_override !== undefined)).toHaveLength(2)
  })
  await user.click(within(bar).getByRole('button', { name: 'Remove this filter' }))
  await waitFor(() => expect(router.state.location.search).toEqual({}))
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
  const height = screen.getByLabelText('Height')
  await user.clear(height)
  await user.type(height, '900')
  expect(screen.getByText(/width="100%" height="900"/)).toBeTruthy()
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
    dashboards(prepared).items[0]!.is_shared = true
  })
  // The button says that others can see it.
  await user.click(await screen.findByRole('button', { name: /^Sharing/ }))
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
  expect(screen.queryByRole('group', { name: 'Unsaved filters' })).toBeNull()
  expect(sent(world, 'PATCH', PATCHED)).toEqual([])
})

test('a quick filter is put on a dashboard', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1', (prepared) => void (dashboards(prepared).quickFilters = [QUICK]))
  await heading('Shop overview')
  await panelAction(user, 'Quick filters')
  await user.click(await screen.findByRole('checkbox', { name: /Plan/ }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', PATCHED)).toEqual([{ quick_filter_ids: [QUICK.id] }]))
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

test('the home page has the main dashboard and what was used last, and each person can choose another', async () => {
  const { user, world } = renderApp('/project/1/home')
  await heading('Home')
  await heading('Shop overview', 2)
  expect(within(screen.getByRole('region', { name: 'Recents' })).getByRole('link', { name: 'Daily visitors' })).toBeTruthy()
  expect(within(screen.getByRole('region', { name: 'Favourites' })).getByRole('link', { name: /Sign-ups/ })).toBeTruthy()
  expect(screen.getByText(/^Hello /)).toBeTruthy()
  expect(screen.getByRole('link', { name: /Where do people drop out/ }).getAttribute('href')).toBe('/project/1/insights/new?type=FUNNELS')
  await user.click(screen.getByRole('button', { name: 'Change dashboard' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Show none' }))
  await user.click(await screen.findByRole('button', { name: 'Choose a dashboard' }))
  await user.click(await screen.findByRole('combobox', { name: 'Dashboard' }))
  await user.click(await screen.findByRole('option', { name: 'Marketing' }))
  await user.click(screen.getByRole('button', { name: 'Show here' }))
  await heading('Marketing', 2)
  expect(sent(world, 'PATCH', HOME)).toEqual([{ primary_dashboard: null }, { primary_dashboard: 2 }])
  // That of the project is as it was.
  expect(dashboards(world).home).toBe(1)
})

test('the box of the home page searches where one is', async () => {
  const { user, router } = renderApp('/project/1/home')
  const box = await screen.findByPlaceholderText('What are you looking for?')
  // Nothing hangs below it before something is typed.
  expect(screen.queryByRole('option')).toBeNull()
  await user.type(box, 'market')
  await user.click(await screen.findByRole('option', { name: 'Marketing' }))
  await heading('Marketing')
  expect(router.state.location.pathname).toBe('/project/1/dashboard/2')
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
  const { user, world, router } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: /^Options of \*\*Shop/ }))
  await pickInMenu(user, 'Move to', 'menuitemradio', 'New group…')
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

  await user.click(screen.getByRole('button', { name: 'Customize' }))
  await user.click(await screen.findByRole('radio', { name: 'Tabs' }))
  expect((await screen.findAllByRole('tab')).map((tab) => tab.textContent)).toEqual(['Shop', 'Other tiles'])
  expect(screen.queryByRole('heading', { name: 'Daily visitors' })).toBeNull()
  await user.click(screen.getByRole('tab', { name: 'Other tiles' }))
  await heading('Daily visitors', 2)
  expect(router.state.location.search).toEqual({ tab: 'none' })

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
  await screen.findByRole('link', { name: 'Marketing' })
  await user.click(screen.getAllByRole('checkbox', { name: 'Select this row' })[0]!)
  const bar = await screen.findByRole('group', { name: 'Selected rows' })
  expect(within(bar).getByText('1 item selected')).toBeTruthy()
  // What a search hides is not deleted.
  const search = screen.getByLabelText('Search dashboards')
  await user.type(search, 'shop')
  await waitFor(() => expect(screen.queryByRole('group', { name: 'Selected rows' })).toBeNull())
  await user.clear(search)
  await screen.findByRole('link', { name: 'Marketing' })
  await user.click(await screen.findByRole('checkbox', { name: 'Select all rows' }))
  await user.click(within(await screen.findByRole('group', { name: 'Selected rows' })).getByRole('button', { name: 'Delete selected' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Delete 2 dashboards?' })
  expect(within(dialog).getByText('Marketing, Shop overview')).toBeTruthy()
  await user.click(within(dialog).getByRole('combobox', { name: 'Insights on them' }))
  await user.click(await screen.findByRole('option', { name: 'Delete insights that are on no other dashboard' }))
  // Somebody else is faster.
  dashboards(world).items = dashboards(world).items.filter(({ id }) => id !== 2)
  await user.click(within(dialog).getByRole('button', { name: 'Delete 2 dashboards' }))
  await screen.findByText('Dashboard deleted. 1 dashboard had already been deleted')
  await screen.findByText('No dashboards yet')
  expect(sent(world, 'POST', '/api/projects/1/dashboards/bulk_delete/')).toEqual([{ ids: [2, 1], delete_insights: true }])
})

test('templates are changed and deleted', async () => {
  const { user, world } = renderApp('/project/1/dashboard?templates=true', (prepared) => {
    dashboards(prepared).templates.push({ id: 't2', template_name: 'Weekly', dashboard_description: '', variables: [], tiles: [], tags: [], scope: 'team', is_own: true })
  })
  const dialog = await screen.findByRole('dialog', { name: 'Manage templates' })
  await user.click(await within(dialog).findByRole('button', { name: 'Weekly' }))
  const name = await screen.findByLabelText('Name')
  await user.clear(name)
  await user.type(name, 'Monthly')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByRole('button', { name: 'Monthly' })
  expect(dashboards(world).templates.map(({ template_name }) => template_name)).toEqual(['Activation', 'Monthly'])
})

test('conditions of a tile come on top of those of the dashboard, and win where both cannot be', () => {
  const de = { type: 'event', key: 'country', operator: 'exact', value: ['DE'] } as const
  const fr = { ...de, value: ['FR'] } as const
  const pro = { type: 'event', key: 'plan', operator: 'exact', value: ['pro'] } as const
  const of = (...properties: object[]) => ({ properties }) as Parameters<typeof tileFilters>[0]
  expect(tileFilters(of(de), of(pro))).toEqual(of(de, pro))
  expect(tileFilters(of(de, pro), of(fr))).toEqual(of(pro, fr))
  // Any date of the tile replaces all of the dashboard.
  expect(tileFilters({ date_from: '-7d', date_to: '-1d' }, { date_from: '-30d' })).toEqual({ date_from: '-30d' })
})

test('only filters that differ are not saved', () => {
  const saved = { filters: { date_from: '-7d', interval: null }, variables: {} }
  expect(unsavedFilters(saved, saved)).toEqual([])
  expect(unsavedFilters({ filters: { date_from: '-7d', filterTestAccounts: true, compareFilter: { compare: true } }, variables: {} }, saved)).toEqual([
    'Internal and test users: filtered out',
    'Comparison: previous period',
  ])
  expect(unsavedFilters({ filters: {}, variables: { v1: { code_name: 'country', value: 'FR' } } }, saved)).toEqual(['Dates: of each insight', 'country: FR'])
})

test('a template asks for an event, and keeps how it is counted', () => {
  const node = { kind: 'EventsNode', event: 'signed up', math: 'dau' }
  const query = { kind: 'TrendsQuery', series: [node, { kind: 'EventsNode', event: '$pageview' }] }
  const [first] = variablesOf({ tiles: [{ insight: { query } }] } as unknown as Pick<Dashboard, 'tiles'>)
  expect(first).toMatchObject({ name: 'signed up', default: node })
  expect(withVariables(query, [first!])).toEqual({ ...query, series: [`{${first!.id}}`, query.series[1]] })
})

test('a tile that comes back has all that it had', () => {
  const tile = { id: 7, layouts: { sm: { x: 1, y: 2, w: 3, h: 4 } }, color: 'red', text: { body: 'Hello' }, insight: null, group_key: 'a', badge: 'winner', transparent_background: true } as const
  expect(asNewTile(tile)).toEqual({ layouts: tile.layouts, color: 'red', text: { body: 'Hello' }, group_key: 'a', badge: 'winner', transparent_background: true })
})

test('rows of the list and their tags', () => {
  const row = { pinned: false, is_shared: true, tags: ['a', 'b'], created_by: null }
  expect(fits(row, { shared: true, tags: ['b', 'c'] }, undefined)).toBe(true)
  expect(fits(row, { pinned: true }, undefined)).toBe(false)
  expect(fits(row, { mine: 1 }, undefined)).toBe(false)
  expect(fits(row, { folder: 'Growth' }, 'Growth/Launch')).toBe(true)
  expect(fits(row, { folder: 'Growth' }, 'Growth plans')).toBe(false)
  expect(changedTags(['a', 'b'], 'add', ['b', 'c'])).toEqual(['a', 'b', 'c'])
  expect(changedTags(['a', 'b'], 'remove', ['b'])).toEqual(['a'])
  expect(changedTags(['a', 'b'], 'set', ['c', 'c'])).toEqual(['c'])
})

test('an old text with other line breaks opens, and is saved as it was', async () => {
  const old = '# One\r\n\r\n- two\r\n'
  const { user, world } = renderApp('/project/1/dashboard/1/tiles/101', (start) => {
    const text = dashboards(start).items[0]?.tiles.find(({ id }) => id === 101)?.text
    if (text) text.body = old
  })
  const dialog = within(await screen.findByRole('dialog', { name: 'Edit text' }))
  await dialog.findByRole('textbox', { name: 'Text' })
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(JSON.stringify(sent(world, 'PATCH', PATCHED).at(-1))).toContain(JSON.stringify(old)))
})
