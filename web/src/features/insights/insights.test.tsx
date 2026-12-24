import { act, screen, waitFor, within } from '@testing-library/react'
import { expect, onTestFinished, test, vi } from 'vitest'

import { alerts } from '@/features/alerts/mock'
import { fail } from '@/testing/mock'
import { queryAnswers } from '@/testing/query'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { LOSS_TEXT } from './loss'
import { lostLooks } from './lost-looks'
import { insights, makeInsight } from './mock'

type User = ReturnType<typeof renderApp>['user']

/** A project that has said who its test users are. Without that, nobody can leave them out. */
function withRules(world: World) {
  const filters = [{ type: 'person', key: 'email', operator: 'not_icontains', value: 'example.com' }]
  const settings = { id: 1, name: 'Production', timezone: 'Europe/Berlin', week_start_day: 0, settings: {}, app_urls: [], path_cleaning_filters: [], test_account_filters: filters }
  world.intercept = ({ method, path }) => (method === 'GET' && path === '/api/environments/1/' ? Response.json(settings) : undefined)
}

/** Opens a card of the editor. */
async function openSection(user: User, name: string) {
  const section = within(await screen.findByRole('region', { name }))
  await user.click(section.getByRole('button', { name: new RegExp(`^${name}`), expanded: false }))
  return section
}

/** One line of the panel at the right, which starts closed. */
async function inPanel(user: User, name: string) {
  const toggle = await screen.findByRole('button', { name: /^(Open|Close) the panel/ })
  if (toggle.getAttribute('aria-expanded') !== 'true') await user.click(toggle)
  return within(await screen.findByRole('complementary', { name: 'About this page' })).findByRole('button', { name })
}

async function rename(user: User, from: string, to: string) {
  await user.click(within(await screen.findByRole('heading', { name: from, level: 1 })).getByRole('button'))
  const box = screen.getByRole('textbox', { name: 'Name' })
  await user.clear(box)
  await user.type(box, `${to}{Enter}`)
}

const isUnchanged = () => screen.findByRole('button', { name: 'No changes' })

const lastQuery = (world: World) => sent(world, 'POST', '/api/environments/1/query/').at(-1)?.query as Record<string, unknown> | undefined

test('finds, filters and stars insights', async () => {
  const { world, user, router } = renderApp('/project/1/insights')
  const table = await screen.findByRole('table', { name: 'Insights' })
  expect(await within(table).findByText('Visits per day')).toBeTruthy()
  // Without a name, the query says what it is.
  expect(within(table).getByText('Stickiness of Pageview')).toBeTruthy()

  await user.type(screen.getByRole('searchbox', { name: 'Search for insights' }), 'order')
  await waitFor(() => expect(within(table).queryByText('Visits per day')).toBeNull())
  await waitFor(() => expect(router.state.location.search).toMatchObject({ search: 'order' }))
  await user.click(screen.getByRole('button', { name: 'Add to favourites: From visit to order' }))
  await waitFor(() => expect(insights(world).items[1]?.favorited).toBe(true))

  await user.type(screen.getByRole('searchbox', { name: 'Search for insights' }), ' nothing like it')
  expect(await screen.findByText('No insight fits')).toBeTruthy()
})

test('insights that belong to an alert on logs are not in the list', async () => {
  const { world } = renderApp('/project/1/insights', (start) => {
    insights(start).items[2]!.description = 'Made for an alert on logs.'
  })
  expect(await screen.findByText('Visits per day')).toBeTruthy()
  expect(screen.queryByText('Who comes back')).toBeNull()
  const asked = world.requests.find(({ path }) => path === '/api/projects/1/insights/')
  expect(new URLSearchParams(asked?.query).get('hide_log_alerts')).toBe('true')
})

test('the list has tabs, filters and an order in its address', async () => {
  const { world, user, router } = renderApp('/project/1/insights', (start) => {
    insights(start).items[3]!.created_by = { id: 9, first_name: 'Kim Sample', email: 'kim@example.com' }
    const { subscriptions } = alerts(start)
    subscriptions.push({ ...subscriptions[0]!, id: 77, title: 'Daily visits', resource_type: 'insight', dashboard: null, insight: 1, insight_short_id: 'insight1', resource_name: 'Visits per day' })
  })
  const table = await screen.findByRole('table', { name: 'Insights' })
  expect(await within(table).findByText('Ways through the shop')).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'My insights' }))
  await waitFor(() => expect(screen.queryByText('Ways through the shop')).toBeNull())
  expect(router.state.location.search).toMatchObject({ tab: 'yours' })

  await user.click(screen.getByRole('tab', { name: 'All insights' }))
  await user.click(await screen.findByRole('button', { name: 'Tags' }))
  await user.click(await screen.findByRole('checkbox', { name: 'marketing' }))
  await user.keyboard('{Escape}')
  expect(await screen.findByRole('button', { name: 'Tags: marketing' })).toBeTruthy()
  await waitFor(() => expect(screen.queryByText('Who comes back')).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Name' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ tags: ['marketing'], order: 'name' }))
  const asked = world.requests.filter(({ path }) => path === '/api/projects/1/insights/').at(-1)
  expect(new URLSearchParams(asked?.query).get('tags')).toBe('["marketing"]')

  await user.click(screen.getByRole('tab', { name: 'Notifications' }))
  expect(await screen.findByRole('table', { name: 'Notifications' })).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Alerts' }))
  const watched = within(await screen.findByRole('table', { name: 'Alerts' }))
  expect((await watched.findAllByRole('link', { name: 'Visits per day' })).length).toBeGreaterThan(0)
  expect(router.state.location.search).toEqual({ tab: 'alerts' })
})

test('the menu of a row renames, copies and deletes', async () => {
  const { world, user } = renderApp('/project/1/insights')
  const rowOf = async (name: string) => within((await screen.findByText(name)).closest('tr')!)
  const choose = async (name: string, action: string) => {
    await user.click((await rowOf(name)).getByRole('button', { name: 'More' }))
    await user.click(await screen.findByRole('menuitem', { name: action }))
  }
  await choose('Who comes back', 'Rename')
  const dialog = within(await screen.findByRole('dialog', { name: 'Rename insight' }))
  await user.clear(dialog.getByRole('textbox', { name: 'Name' }))
  await user.type(dialog.getByRole('textbox', { name: 'Name' }), 'Weekly guests')
  await user.click(dialog.getByRole('button', { name: 'Rename' }))
  expect(await screen.findByText('Weekly guests')).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight3/')).toEqual([{ name: 'Weekly guests' }])

  await choose('Weekly guests', 'Duplicate')
  expect(await screen.findByText('Weekly guests (copy)')).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/insights/')[0]).toMatchObject({ copy_of: 3 })

  await choose('Weekly guests (copy)', 'Delete insight')
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(screen.queryByText('Weekly guests (copy)')).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByText('Weekly guests (copy)')).toBeTruthy()
})

test('several insights get tags, or are deleted, at once', async () => {
  const { world, user } = renderApp('/project/1/insights')
  const tick = async (name: string) => user.click(within((await screen.findByText(name)).closest('tr')!).getByRole('checkbox'))
  await tick('Visits per day')
  await tick('From visit to order')
  expect(await screen.findByText('2 items selected')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Edit tags' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Tags of 2 insights' }))
  await user.type(dialog.getByRole('combobox', { name: 'Add' }), 'core')
  await user.click(await screen.findByRole('option', { name: 'core' }))
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(insights(world).items.slice(0, 2).map(({ tags }) => tags)).toEqual([['marketing', 'core'], ['shop', 'core']]))

  await tick('Who comes back')
  await user.click(await screen.findByRole('button', { name: 'Delete selected' }))
  await user.click(within(await screen.findByRole('alertdialog', { name: 'Delete 1 insight?' })).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(screen.queryByText('Who comes back')).toBeNull())
  expect(insights(world).items[2]?.deleted).toBe(true)
  await waitFor(() => expect(screen.queryByRole('group', { name: 'Selected rows' })).toBeNull())
})

test('a long list has pages', async () => {
  const { user, router } = renderApp('/project/1/insights?order=name&search=Insight%20', (world) => {
    const { items } = insights(world)
    items.splice(0, items.length, ...Array.from({ length: 31 }, (_, index) => makeInsight(index + 1, `Insight ${String(index + 1).padStart(2, '0')}`, { kind: 'HogQLQuery', query: 'select 1' })))
  })
  expect(await screen.findByText('Insight 30')).toBeTruthy()
  expect(screen.queryByText('Insight 31')).toBeNull()
  const pages = within(screen.getByRole('navigation', { name: 'Pages' }))
  expect(pages.getByText('1–30 of 31 insights')).toBeTruthy()
  await user.click(pages.getByRole('button', { name: 'Next page' }))
  expect(await screen.findByText('Insight 31')).toBeTruthy()
  expect(router.state.location.search).toMatchObject({ page: 2 })
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Next page' }).disabled).toBe(true)
})

test('a new insight is made, saved and opened', async () => {
  const { world, user, router } = renderApp('/project/1/insights/new')
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'TrendsQuery' }))
  await user.click(await screen.findByRole('button', { name: 'Funnels' }))
  expect((await screen.findAllByText('Add at least two steps.')).length).toBeGreaterThan(0)
  expect(screen.getByRole('button', { name: 'Save' }).getAttribute('aria-disabled')).toBe('true')

  await user.click(screen.getByRole('button', { name: 'Add step' }))
  await user.click(await screen.findByRole('option', { name: 'order placed' }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'FunnelsQuery', series: [{ event: '$pageview' }, { event: 'order placed' }] }))
  // Someone can send the address before anything is saved.
  await waitFor(() => expect(router.state.location.search).toMatchObject({ q: { kind: 'FunnelsQuery' } }))

  await rename(user, 'Pageview → order placed', 'Orders')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('link', { name: 'Edit' })).toBeTruthy()
  expect(screen.getByRole('heading', { name: 'Orders', level: 1 })).toBeTruthy()
  expect(router.state.location.pathname).toMatch(/^\/project\/1\/insights\/insight\d+$/)
  expect(insights(world).items.at(-1)).toMatchObject({ name: 'Orders', query: { kind: 'InsightVizNode', source: { kind: 'FunnelsQuery' } } })
  // It is no draft any more.
  expect(localStorage.getItem('insight-draft:1')).toBeNull()
})

test('a new insight that nobody saved is offered again', async () => {
  const { user, router, world } = renderApp('/project/1/insights/new')
  await user.click(await screen.findByRole('button', { name: 'Lifecycle' }))
  await waitFor(() => expect(localStorage.getItem('insight-draft:1')).toContain('LifecycleQuery'))
  await act(() => router.navigate({ to: '/project/$teamId/insights', params: { teamId: 1 } }))
  const row = within(await screen.findByRole('group', { name: 'Unsaved insight' }))
  expect(row.getByText('Draft')).toBeTruthy()
  await act(() => router.navigate({ to: '/project/$teamId/insights/new', params: { teamId: 1 } }))
  await user.click(await screen.findByRole('button', { name: 'Click here to view it.' }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'LifecycleQuery' }))

  await act(() => router.navigate({ to: '/project/$teamId/insights', params: { teamId: 1 } }))
  await user.click(await screen.findByRole('button', { name: 'Actions of the draft' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Discard draft' }))
  await waitFor(() => expect(screen.queryByRole('group', { name: 'Unsaved insight' })).toBeNull())
})

test('the menu for a new insight has forms of trends that are ready', async () => {
  const { world, user } = renderApp('/project/1/insights')
  await user.click(await screen.findByRole('button', { name: 'New' }))
  const menu = within(await screen.findByRole('dialog', { name: 'New insight' }))
  expect(menu.getAllByRole('link')).toHaveLength(11)
  await user.click(menu.getByRole('link', { name: /^Pie chart/ }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ series: [{ math: 'dau' }], trendsFilter: { display: 'ActionsPie' }, breakdownFilter: { breakdown: '$device_type' } }))
  expect(await screen.findByRole('combobox', { name: 'Chart type' })).toBeTruthy()
})

test('changes are saved, and only what was changed', async () => {
  const { world, user, router } = renderApp('/project/1/insights/insight1/edit', withRules)
  expect(await screen.findByRole('heading', { name: 'Visits per day', level: 1 })).toBeTruthy()
  expect((await isUnchanged()) as HTMLButtonElement).toHaveProperty('disabled', true)
  const filters = await openSection(user, 'Filters')
  await user.click(await filters.findByRole('switch', { name: 'Filter out internal and test users' }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ filterTestAccounts: true }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  // Saved, there is nothing more to edit.
  expect(await screen.findByRole('link', { name: 'Edit' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/insights/insight1')
  const [body] = sent(world, 'PATCH', '/api/projects/1/insights/insight1/')
  expect(Object.keys(body ?? {})).toEqual(['query'])
  expect(body?.query).toMatchObject({ source: { filterTestAccounts: true, trendsFilter: { display: 'ActionsLineGraph' } } })

  // A name is saved at once, with a way back.
  await rename(user, 'Visits per day', 'Visits')
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/').at(-1)).toEqual({ name: 'Visits' }))
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('heading', { name: 'Visits per day', level: 1 })).toBeTruthy()
})

test('Save has other ways behind its arrow', async () => {
  const { world, user, router } = renderApp('/project/1/insights/insight1/edit')
  const others = async (name: string) => {
    await user.click(await screen.findByRole('button', { name: 'Other ways to save' }))
    await user.click(await screen.findByRole('menuitem', { name }))
  }
  await user.click(await screen.findByRole('button', { name: 'Stickiness' }))
  await others('Save & continue editing')
  await isUnchanged()
  expect(router.state.location.pathname).toBe('/project/1/insights/insight1/edit')
  expect(insights(world).items[0]?.query).toMatchObject({ source: { kind: 'StickinessQuery' } })

  await others('Save as…')
  const dialog = within(await screen.findByRole('dialog', { name: 'Save as new insight' }))
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Visits per day (copy)', level: 1 })).toBeTruthy()
  expect(insights(world).items.at(-1)).toMatchObject({ name: 'Visits per day (copy)', query: { source: { kind: 'StickinessQuery' } } })
})

test('somebody who only looks changes nothing for others', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1')
  expect(await screen.findByRole('link', { name: 'Edit' })).toBeTruthy()
  // The settings are only there for editing.
  expect(screen.queryByRole('region', { name: 'Series' })).toBeNull()
  await user.click(await screen.findByRole('button', { name: /^Date range/ }))
  await user.click(await screen.findByRole('button', { name: 'Last 14 days' }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ dateRange: { date_from: '-14d' } }))
  await user.click(await screen.findByRole('button', { name: 'Reset' }))
  // The numbers of before are still known, so nothing is asked again.
  expect(await screen.findByRole('button', { name: 'Date range: Last 7 days' })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')).toEqual([])
})

test('says when the filters of a dashboard count, and lets go of them', async () => {
  const dashboard = JSON.stringify({ id: 21, filtersOverride: { date_from: '-30d' } })
  const { world, user } = renderApp(`/project/1/insights/insight1?dashboard=${encodeURIComponent(dashboard)}`)
  expect(await screen.findByText(/You are viewing this insight with the filters of/)).toBeTruthy()
  const last = () => sent(world, 'POST', '/api/environments/1/query/').at(-1)
  await waitFor(() => expect(last()?.filters_override).toMatchObject({ date_from: '-30d' }))
  await user.click(screen.getByRole('button', { name: 'Discard overrides' }))
  await waitFor(() => expect(screen.queryByText(/You are viewing this insight/)).toBeNull())
  await waitFor(() => expect(last()?.filters_override).toBeUndefined())
})

test('the look of a result is stored, and nothing is calculated again', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1/edit')
  await screen.findByRole('region', { name: 'Detailed results' })
  const before = sent(world, 'POST', '/api/environments/1/query/').length
  await user.click(screen.getByRole('button', { name: 'Options' }))
  const looks = within(await screen.findByRole('group', { name: 'Look of each result' }))
  await user.click(looks.getByRole('button', { name: /^Colour of/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Green' }))
  await user.type(looks.getByRole('textbox'), 'Visits')
  await user.click(screen.getByRole('switch', { name: 'Show values on series' }))
  expect(screen.queryByRole('switch', { name: 'Begin at zero' })).toBeNull()
  await user.click(screen.getByRole('tab', { name: 'Axes' }))
  await user.click(await screen.findByRole('switch', { name: 'Begin at zero' }))
  await user.type(await screen.findByRole('spinbutton', { name: 'Lowest value of the axis' }), '5')
  await user.keyboard('{Escape}')
  expect(await screen.findByRole('button', { name: /^Options\s*\(3\)$/ })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')).toHaveLength(1))
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')[0]?.query).toMatchObject({
    source: {
      trendsFilter: {
        display: 'ActionsLineGraph',
        showValuesOnSeries: true,
        yAxisStartAtZero: false,
        yAxisMin: 5,
        resultCustomizations: { '{"series":0}': { assignmentBy: 'value', color: 'preset-7', label: 'Visits' } },
      },
    },
  })
  expect(sent(world, 'POST', '/api/environments/1/query/')).toHaveLength(before)
})

test('the table below the chart hides series and sums them up', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1/edit', (start) => {
    const { source } = insights(start).items[0]!.query as unknown as { source: { series: object[] } }
    source.series = [...source.series, { kind: 'EventsNode', event: 'order placed' }]
  })
  const table = within(await screen.findByRole('region', { name: 'Detailed results' }))
  await user.click(await table.findByRole('checkbox', { name: 'Show order placed' }))
  await user.click(table.getByRole('button', { name: 'Total sum' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Median' }))
  expect(await table.findByRole('button', { name: 'Median' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')).toHaveLength(1))
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')[0]?.query).toMatchObject({
    source: { trendsFilter: { detailedResultsAggregationType: 'median', resultCustomizations: { '{"series":1}': { hidden: true } } } },
  })
})

test('the people behind a value, with their recordings', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1')
  const table = within(await screen.findByRole('region', { name: 'Detailed results' }))
  await user.click((await table.findAllByRole('button', { name: /Show the people$/ })).at(-1)!)
  const panel = within(await screen.findByRole('dialog'))
  expect(await panel.findByText('ada@example.com')).toBeTruthy()
  expect(panel.getByRole('status').textContent).toBe('3 unique persons')
  const people = sent(world, 'POST', '/api/environments/1/query/').map(({ query }) => query as Record<string, unknown>).filter(({ kind }) => kind === 'ActorsQuery')
  expect(people.at(-1)).toMatchObject({ source: { kind: 'InsightActorsQuery', includeRecordings: true }, select: ['actor', 'event_count', 'matched_recordings'] })
  // Only the first one was recorded.
  const recordings = panel.getAllByRole('button', { name: 'View recording' })
  expect(recordings.map((button) => button.getAttribute('aria-disabled') === 'true')).toEqual([false, true, true])
  await user.click(panel.getByRole('button', { name: 'Show more about ada@example.com' }))
  expect(await panel.findByRole('table', { name: 'Properties of ada@example.com' })).toBeTruthy()
  expect(panel.getByRole('link', { name: 'Open as new insight' })).toBeTruthy()
  expect(panel.getByRole('link', { name: 'View events' }).getAttribute('href')).toContain('/project/1/activity/explore')
})

test('going back to a kind brings its settings back', async () => {
  const { user, router } = renderApp('/project/1/insights/insight3/edit')
  await user.click(await screen.findByRole('button', { name: 'Trends' }))
  await user.click(await screen.findByRole('switch', { name: 'Formula mode' }))
  await user.type(screen.getByRole('textbox', { name: 'Formula 1' }), 'a * 2')
  await user.click(screen.getByRole('button', { name: 'Paths' }))
  expect(await screen.findByRole('button', { name: 'Paths start at: anything' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Trends' }))
  expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Formula 1' }).value).toBe('A * 2')
  await user.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(await screen.findByRole('link', { name: 'Edit' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/insights/insight3')
})

test('duplicates and deletes from the panel', async () => {
  const { world, user, router } = renderApp('/project/1/insights/insight2')
  await user.click(await inPanel(user, 'Duplicate'))
  expect(await screen.findByRole('heading', { name: 'From visit to order (copy)', level: 1 })).toBeTruthy()
  // A copy is there to be changed.
  expect(router.state.location.pathname).toMatch(/\/edit$/)
  expect(sent(world, 'POST', '/api/projects/1/insights/')[0]).toMatchObject({ copy_of: 2 })
  expect(insights(world).items.at(-1)).toMatchObject({ tags: ['shop'], query: insights(world).items[1]?.query })

  await user.click(await inPanel(user, 'Delete insight'))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/insights'))
  expect(insights(world).items.at(-1)?.deleted).toBe(true)
  await screen.findByText('From visit to order')
  expect(screen.queryByText('From visit to order (copy)')).toBeNull()

  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByText('From visit to order (copy)')).toBeTruthy()
  expect(await screen.findByText('Undone')).toBeTruthy()
})

test('an insight goes to another project of the organisation', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1')
  await user.click(await inPanel(user, 'Copy to another project'))
  const dialog = within(await screen.findByRole('dialog', { name: 'Copy to another project' }))
  await user.click(dialog.getByRole('combobox'))
  await user.click(await screen.findByRole('option', { name: 'Staging' }))
  await user.click(dialog.getByRole('button', { name: 'Copy' }))
  expect((await dialog.findByRole('link', { name: 'Open it' })).getAttribute('href')).toMatch(/^\/project\/3\/insights\//)
  expect(sent(world, 'POST', '/api/projects/3/insights/')[0]).toMatchObject({ name: 'Visits per day', tags: ['marketing'] })
})

test('an insight becomes SQL', async () => {
  const { world, user, router } = renderApp('/project/1/insights/insight1/edit')
  const kinds = within(await screen.findByRole('group', { name: 'Kind of insight' }))
  await user.click(kinds.getByRole('button', { name: 'SQL' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/sql'))
  expect(router.state.location.search).toMatchObject({ q: 'SELECT count() FROM events' })
  expect(sent(world, 'POST', '/api/environments/1/query/').some(({ query }) => (query as { kind: string }).kind === 'InsightSqlQuery')).toBe(true)
})

test('the windows of an insight have addresses', async () => {
  const { user, router } = renderApp('/project/1/insights/insight1')
  await user.click(await screen.findByRole('button', { name: 'Monitor' }))
  await user.click(await screen.findByRole('menuitem', { name: /^Alerts/ }))
  expect(await screen.findByRole('dialog', { name: 'Manage alerts' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/insights/insight1/alerts')
  await act(() => router.navigate({ to: '/project/$teamId/insights/$shortId/sharing', params: { teamId: 1, shortId: 'insight1' } }))
  expect(await screen.findByRole('dialog', { name: 'Share Visits per day' })).toBeTruthy()
})

test('what is missing or wrong is said', async () => {
  const { world } = renderApp('/project/1/insights/gone')
  expect(await screen.findByText('This insight does not exist')).toBeTruthy()
  expect(world.requests.some(({ path }) => path.endsWith('/insights/viewed/'))).toBe(false)
})

test('a query with a mistake keeps the editor', async () => {
  renderApp('/project/1/insights/insight1/edit', (world) => {
    queryAnswers(world).kinds.TrendsQuery = () => {
      throw fail(400, 'invalid_input', 'Formula 1 has a mistake.', 'query')
    }
  })
  expect(await screen.findByText('Formula 1 has a mistake.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Add graph series' })).toBeTruthy()
})

test('results of SQL are rows, and they are edited in the SQL editor', async () => {
  const { router } = renderApp('/project/1/insights/insight7')
  expect(await screen.findByRole('cell', { name: '4210' })).toBeTruthy()
  await act(() => router.navigate({ to: '/project/$teamId/insights/$shortId/edit', params: { teamId: 1, shortId: 'insight7' } }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/sql'))
  expect(router.state.location.search).toMatchObject({ insight: 'insight7' })
})

test('SQL that was saved as a chart is a chart', async () => {
  renderApp('/project/1/insights/insight7', (world) => {
    const item = insights(world).items[6]
    if (item?.query) item.query = { ...item.query, display: 'ActionsBar' }
  })
  expect(await screen.findByRole('figure', { name: 'Largest orders' })).toBeTruthy()
  expect(screen.queryByRole('cell', { name: '4210' })).toBeNull()
})

test('trends as a box plot and as heat maps', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1/edit')
  const choose = async (name: string) => {
    await user.click(await screen.findByRole('combobox', { name: 'Chart type' }))
    await user.click(await screen.findByRole('option', { name: new RegExp(`^${name}`) }))
  }
  expect(await screen.findByRole('region', { name: 'Detailed results' })).toBeTruthy()
  for (const [name, display] of [
    ['Calendar heatmap', 'CalendarHeatmap'],
    ['2D heatmap', 'TwoDimensionalHeatmap'],
  ] as const) {
    await choose(name)
    await waitFor(() => expect(lastQuery(world)).toMatchObject({ trendsFilter: { display } }))
    // They are tables themselves.
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Detailed results' })).toBeNull())
    expect(await screen.findByRole('figure', { name: 'Visits per day' })).toBeTruthy()
  }
  await choose('Box plot')
  expect(await screen.findByText('A numeric property must be selected for box plot.')).toBeTruthy()
})

test('says that a copied insight lost something', async () => {
  const { user, world } = renderApp('/project/1/insights/insight1', (world) => {
    insights(world).items[0]!.import_loss = [{ path: 'properties[0]', message: 'the key is missing' }]
  })
  expect((await screen.findByText('the key is missing')).textContent).toContain('properties[0]')
  // Also in the chart, and so in the image and the CSV.
  const chart = await screen.findByRole('figure', { name: 'Visits per day' })
  expect(await within(chart).findByText(LOSS_TEXT)).toBeTruthy()

  await user.click(screen.getByRole('button', { name: 'I have checked it, hide this' }))
  await waitFor(() => expect(screen.queryByText(LOSS_TEXT)).toBeNull())
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')).toEqual([{ import_loss: null }])
})

test('a funnel of sessions or of an expression', async () => {
  const { world, user } = renderApp('/project/1/insights/insight2/edit')
  await openSection(user, 'Funnel settings')
  const choose = async (name: string) => {
    await user.click(await screen.findByRole('combobox', { name: 'Who is counted' }))
    await user.click(await screen.findByRole('option', { name }))
  }
  const counted = () => (lastQuery(world)?.funnelsFilter as Record<string, unknown> | undefined)?.funnelAggregateByHogQL
  await choose('Sessions')
  await waitFor(() => expect(counted()).toBe('properties.$session_id'))
  await choose('An SQL expression')
  const box = await screen.findByRole<HTMLInputElement>('textbox', { name: 'Expression that is counted' })
  await user.clear(box)
  await user.type(box, 'properties.order_id')
  await waitFor(() => expect(counted()).toBe('properties.order_id'))
  await choose('Persons')
  // As it was when it was opened.
  expect(await isUnchanged()).toBeTruthy()
  expect(screen.queryByRole('textbox', { name: 'Expression that is counted' })).toBeNull()
})

test('retention with other periods, more events and amounts', async () => {
  const { world, user } = renderApp('/project/1/insights/insight3/edit')
  const filter = () => lastQuery(world)?.retentionFilter as Record<string, unknown> | undefined
  const choose = async (box: string, name: string | RegExp) => {
    await user.click(await screen.findByRole('combobox', { name: box }))
    await user.click(await screen.findByRole('option', { name }))
  }
  await choose('On or after', 'on or after that period')
  await user.click(screen.getByRole('switch', { name: 'Periods of different lengths' }))
  const lengths = screen.getByRole('textbox', { name: 'Lengths of the periods' })
  await user.clear(lengths)
  await user.type(lengths, '2, 5')
  expect(screen.getByText('Day 0, then day 1–2, 3–7.')).toBeTruthy()
  await waitFor(() => expect(filter()).toMatchObject({ cumulative: true, retentionCustomBrackets: [2, 5] }))
  await user.type(lengths, ', x')
  expect(screen.getByText(/Write whole numbers/)).toBeTruthy()

  // The server cannot do both.
  await openSection(user, 'Calculation options')
  await choose('When periods begin', /From the first event/)
  await waitFor(() => expect(filter()).toMatchObject({ timeWindowMode: '24_hour_windows' }))
  expect(filter()).not.toHaveProperty('cumulative')
  await choose('What is shown', 'Sum of a property')
  expect(await screen.findByText('Until a property is chosen, people are counted.')).toBeTruthy()
  await waitFor(() => expect(filter()).toMatchObject({ aggregationType: 'sum' }))
  expect(filter()).not.toHaveProperty('timeWindowMode')
})

test('paths around a funnel, with clean addresses', async () => {
  const step = (event: string) => ({ kind: 'EventsNode', event })
  const q = {
    kind: 'PathsQuery',
    pathsFilter: { includeEventTypes: ['$pageview'] },
    funnelPathsFilter: {
      funnelPathType: 'funnel_path_before_step',
      funnelStep: 1,
      funnelSource: { kind: 'FunnelsQuery', series: [step('$pageview'), step('order placed')] },
    },
  }
  const { world, user } = renderApp(`/project/1/insights/new?q=${encodeURIComponent(JSON.stringify(q))}`)
  expect(await screen.findByText('Pageview → order placed')).toBeTruthy()
  await openSection(user, 'Path settings')
  await user.click(screen.getByRole('switch', { name: 'Path cleaning rules' }))
  await user.click(screen.getByRole('combobox', { name: 'Part of their way' }))
  await user.click(await screen.findByRole('option', { name: /^Between/ }))
  await waitFor(() =>
    expect(lastQuery(world)).toMatchObject({
      pathsFilter: { pathReplacements: true },
      funnelPathsFilter: { funnelPathType: 'funnel_path_between_steps', funnelStep: 2 },
    }),
  )
  await user.click(screen.getByRole('button', { name: 'Look at everyone' }))
  await waitFor(() => expect(lastQuery(world)).not.toHaveProperty('funnelPathsFilter'))
})

test('a step of a funnel can be optional', async () => {
  const { world, user } = renderApp('/project/1/insights/insight2/edit')
  const boxes = () => screen.findAllByRole('checkbox', { name: 'Optional' })
  const steps = () => lastQuery(world)?.series as Record<string, unknown>[]
  const before = (await boxes()).length
  await user.click((await boxes())[0]!)
  await waitFor(() => expect(steps()[1]).toMatchObject({ optionalInFunnel: true }))
  // The first step has no such choice.
  expect(steps()).toHaveLength(before + 1)
  await user.click((await boxes())[0]!)
  expect(await isUnchanged()).toBeTruthy()
})

test('what goes with coming through a funnel', async () => {
  const { world, user } = renderApp('/project/1/insights/insight2')
  const asked = (kind: string) => sent(world, 'POST', '/api/environments/1/query/').map(({ query }) => query as Record<string, unknown>).filter((query) => query.kind === kind)
  const open = await screen.findByRole('button', { name: 'What goes with success or failure?' })
  // It reads a lot, so nothing runs by itself.
  expect(asked('FunnelCorrelationQuery')).toEqual([])
  await user.click(open)
  const table = await screen.findByRole('table', { name: 'Correlation' })
  const rows = () => within(table).getAllByRole('row').slice(1).map((row) => row.textContent)
  await waitFor(() => expect(rows()).toHaveLength(2))
  // The strongest first, in both directions.
  expect(rows()[0]).toContain('payment failed')
  expect(rows()[0]).toContain('7.7× lower')
  expect(rows()[1]).toContain('5.2× higher')
  expect(asked('FunnelCorrelationQuery').at(-1)).toMatchObject({ source: { kind: 'FunnelsQuery' }, funnelCorrelationType: 'events' })

  await user.click(within(table).getByRole('button', { name: '260, got lost, payment failed' }))
  const panel = await screen.findByRole('dialog', { name: 'Got lost · payment failed' })
  expect(await within(panel).findByText('ada@example.com')).toBeTruthy()
  expect(asked('ActorsQuery').at(-1)).toMatchObject({
    source: { kind: 'FunnelCorrelationActorsQuery', funnelCorrelationPersonConverted: false, funnelCorrelationPersonEntity: { event: 'payment failed' } },
  })
  await user.keyboard('{Escape}')

  await user.click(await screen.findByRole('button', { name: 'Leave out payment failed' }))
  await waitFor(() => expect(asked('FunnelCorrelationQuery').at(-1)?.funnelCorrelationExcludeEventNames).toContain('payment failed'))
  expect(localStorage.getItem('funnel-correlation:1')).toContain('payment failed')

  await user.click(screen.getByRole('tab', { name: 'Properties of people' }))
  expect(await screen.findByText('Browser: not set')).toBeTruthy()
  expect(asked('FunnelCorrelationQuery').at(-1)).toMatchObject({ funnelCorrelationType: 'properties' })
})

test('names the looks from PostHog that are not drawn', async () => {
  renderApp('/project/1/insights/insight1', (world) => {
    const { source } = insights(world).items[0]!.query as unknown as { source: { trendsFilter?: object } }
    source.trendsFilter = { ...source.trendsFilter, metricColorByDirection: true, showConfidenceIntervals: false }
  })
  expect(await screen.findByText('One setting from PostHog without an effect here')).toBeTruthy()
  expect(screen.getByText('colours of a single number')).toBeTruthy()
})

test('finds lost looks deep in a SQL insight, and none that look the same', () => {
  const chart = (settings: object, display = 'ActionsBar') => ({ kind: 'DataVisualizationNode', display, source: { kind: 'HogQLQuery', query: 'SELECT 1' }, chartSettings: settings })
  const axis = (settings: object) => ({ yAxis: [{ column: 'n', settings }] })
  expect(lostLooks(chart(axis({ formatting: { suffix: '%' }, display: { label: 'Orders', description: 'All of them' } })))).toEqual(['name of a column in a chart or table'])
  expect(lostLooks(chart({}, 'SlopeGraph'))).toHaveLength(1)
  // All of these are drawn.
  const drawn = { ...axis({ formatting: { suffix: '', style: 'none' }, display: { trendLine: false, excludeFromTotal: true } }), legendPosition: 'right', barGap: 0.2, goalLines: [], leftYAxisSettings: { scale: 'logarithmic' } }
  expect(lostLooks({ ...chart(drawn), tableSettings: { pinnedColumns: ['n'] } })).toEqual([])
  expect(lostLooks(null)).toEqual([])
})

test('new insights start with what is usual in the project', async () => {
  const { user, world } = renderApp('/project/1/insights/new', (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
    withRules(start)
  })
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'TrendsQuery', filterTestAccounts: true }))
  await openSection(user, 'Filters')
  const box = () => screen.getByRole('switch', { name: 'Filter out internal and test users' })
  expect(box().getAttribute('aria-checked')).toBe('true')
  for (const kind of ['Retention', 'Paths', 'Stickiness', 'Lifecycle']) {
    await user.click(screen.getByRole('button', { name: kind }))
    await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: `${kind}Query`, filterTestAccounts: true }))
  }
  await user.click(box())
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ filterTestAccounts: false }))
})

test('a stored insight stays as it is stored', async () => {
  const { world } = renderApp('/project/1/insights/insight1', (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  await screen.findByRole('heading', { name: 'Visits per day', level: 1 })
  await waitFor(() => expect(lastQuery(world)).toBeTruthy())
  expect(lastQuery(world)?.filterTestAccounts).toBeUndefined()
})

test('annotations are on the chart until somebody switches them off', async () => {
  // A chart is only drawn if it is in sight and has a width.
  class InSight {
    constructor(private readonly tell: IntersectionObserverCallback) {}
    observe(target: Element) {
      queueMicrotask(() => this.tell([{ isIntersecting: true, target } as unknown as IntersectionObserverEntry], this as unknown as IntersectionObserver))
    }
    disconnect() {}
  }
  vi.stubGlobal('IntersectionObserver', InSight)
  const width = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(800)
  onTestFinished(() => {
    vi.unstubAllGlobals()
    width.mockRestore()
  })
  const { user, world } = renderApp('/project/1/insights/insight1')
  expect(await screen.findByRole('button', { name: /^2 annotations on/ })).toBeTruthy()
  const before = sent(world, 'POST', '/api/environments/1/query/').length
  await user.click(screen.getByRole('button', { name: 'Options' }))
  await user.click(await screen.findByRole('combobox', { name: 'Which annotations' }))
  await user.click(await screen.findByRole('option', { name: 'Of the organisation' }))
  expect(await screen.findByRole('button', { name: /^1 annotation on/ })).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Show annotations' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: /^\d+ annotations? on/ })).toBeNull())
  expect(sent(world, 'POST', '/api/environments/1/query/')).toHaveLength(before)
})

test('Back from a person shows the list of people again, and a closed list stays closed', async () => {
  const { user, router } = renderApp('/project/1/insights/insight2')
  const list = () => screen.findByRole('dialog', { name: /Got lost/ })
  await user.click(await screen.findByRole('button', { name: 'What goes with success or failure?' }))
  await user.click(await screen.findByRole('button', { name: '260, got lost, payment failed' }))
  const address = router.state.location.href
  // The first click opens a card about the person, the second one goes there.
  await user.click(await within(await list()).findByText('ada@example.com'))
  await user.click(within(await list()).getByText('ada@example.com'))
  await waitFor(() => expect(router.state.location.pathname).toContain('/persons/'))
  router.history.back()
  expect(await within(await list()).findByText('ada@example.com')).toBeTruthy()
  // Opening it neither changed the address nor needs one more Back.
  expect(router.state.location.href).toBe(address)
  await user.click(within(await list()).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: /Got lost/ })).toBeNull())
  expect(router.state.location.state.people).toBeUndefined()
}, 20_000)
