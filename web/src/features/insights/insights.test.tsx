import { screen, waitFor, within } from '@testing-library/react'
import { expect, onTestFinished, test, vi } from 'vitest'

import { fail } from '@/testing/mock'
import { queryAnswers } from '@/testing/query'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { LOSS_TEXT } from './loss'
import { lostLooks } from './lost-looks'
import { insights } from './mock'

const lastQuery = (world: World) => sent(world, 'POST', '/api/environments/1/query/').at(-1)?.query as Record<string, unknown> | undefined

test('finds, filters and stars insights', async () => {
  const { world, user, router } = renderApp('/project/1/insights')
  const table = await screen.findByRole('table', { name: 'Insights' })
  expect(await within(table).findByText('Visits per day')).toBeTruthy()
  // Without a name, the query says what it is.
  expect(within(table).getByText('Stickiness of $pageview')).toBeTruthy()

  await user.type(screen.getByRole('searchbox', { name: 'Search insights' }), 'order')
  await waitFor(() => expect(within(table).queryByText('Visits per day')).toBeNull())
  expect(router.state.location.search).toMatchObject({ search: 'order' })
  await user.click(screen.getByRole('button', { name: 'Add to favourites: From visit to order' }))
  await waitFor(() => expect(insights(world).items[1]?.favorited).toBe(true))

  await user.type(screen.getByRole('searchbox', { name: 'Search insights' }), ' nothing like it')
  expect(await screen.findByText('No insight fits')).toBeTruthy()
})

test('a new insight is made, saved and opened', async () => {
  const { world, user, router } = renderApp('/project/1/insights/new')
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'TrendsQuery' }))
  await user.click(await screen.findByRole('button', { name: 'Funnel' }))
  expect((await screen.findAllByText('Add at least two steps.')).length).toBeGreaterThan(0)
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Save' }).disabled).toBe(true)

  await user.click(screen.getByRole('button', { name: 'Add step' }))
  await user.click(await screen.findByRole('option', { name: 'order placed' }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'FunnelsQuery', series: [{ event: '$pageview' }, { event: 'order placed' }] }))
  // Someone can send the address before anything is saved.
  await waitFor(() => expect(router.state.location.search).toMatchObject({ q: { kind: 'FunnelsQuery' } }))

  await user.click(screen.getByRole('button', { name: 'Save' }))
  const dialog = await screen.findByRole('dialog', { name: 'Save insight' })
  await user.type(within(dialog).getByLabelText('Name'), 'Orders')
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Orders' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/insights/insight15')
  expect(insights(world).items.at(-1)).toMatchObject({ name: 'Orders', query: { kind: 'InsightVizNode', source: { kind: 'FunnelsQuery' } } })
})

test('changes are saved, and only what was changed', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1')
  expect(await screen.findByRole('heading', { name: 'Visits per day' })).toBeTruthy()
  const save = screen.getByRole<HTMLButtonElement>('button', { name: 'Save' })
  expect(save.disabled).toBe(true)
  await user.click(screen.getByRole('switch', { name: 'Leave out internal and test users' }))
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ filterTestAccounts: true }))
  await user.click(save)
  await waitFor(() => expect(save.disabled).toBe(true))
  const [body] = sent(world, 'PATCH', '/api/projects/1/insights/insight1/')
  expect(Object.keys(body ?? {})).toEqual(['query'])
  expect(body?.query).toMatchObject({ source: { filterTestAccounts: true, trendsFilter: { display: 'ActionsLineGraph' } } })

  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Name, description and tags' }))
  const dialog = await screen.findByRole('dialog')
  await user.clear(within(dialog).getByLabelText('Name'))
  await user.type(within(dialog).getByLabelText('Name'), 'Visits')
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Visits' })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/').at(-1)).toEqual({ name: 'Visits' })

  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'History' }))
  expect(await screen.findByText(/Robin Example updated this: name/)).toBeTruthy()
})

test('the look of a result is stored, and nothing is calculated again', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1')
  const looks = within(await screen.findByRole('group', { name: 'Look of each result' }))
  const before = sent(world, 'POST', '/api/environments/1/query/').length
  await user.click(looks.getByRole('button', { name: /^Colour of/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Green' }))
  await user.type(looks.getByRole('textbox'), 'Visits')
  await user.click(screen.getByRole('switch', { name: 'Show values on the chart' }))
  expect(screen.queryByRole('switch', { name: 'Start the axis at zero' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'More looks' }))
  await user.click(screen.getByRole('switch', { name: 'Start the axis at zero' }))
  await user.type(screen.getByRole('spinbutton', { name: 'Lowest value of the axis' }), '5')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')).toHaveLength(1))
  expect(sent(world, 'PATCH', '/api/projects/1/insights/insight1/')[0]?.query).toMatchObject({
    source: {
      trendsFilter: {
        display: 'ActionsLineGraph',
        showValuesOnSeries: true,
        yAxisStartAtZero: false,
        yAxisMin: 5,
        resultCustomizations: { '{"series":0}': { assignmentBy: 'value', color: 'preset-6', label: 'Visits' } },
      },
    },
  })
  await user.click(screen.getByRole('button', { name: 'More looks' }))
  expect(screen.getByRole('button', { name: 'More looks (2 set)' })).toBeTruthy()
  expect(sent(world, 'POST', '/api/environments/1/query/')).toHaveLength(before)
})

test('going back to a kind brings its settings back', async () => {
  const { user } = renderApp('/project/1/insights/insight3')
  await user.click(await screen.findByRole('button', { name: 'Trends' }))
  await user.click(await screen.findByRole('button', { name: 'Add formula' }))
  await user.type(screen.getByRole('textbox', { name: 'Formula 1' }), 'A * 2')
  await user.click(screen.getByRole('button', { name: 'Paths' }))
  expect(await screen.findByRole('textbox', { name: 'Start at' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Trends' }))
  expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Formula 1' }).value).toBe('A * 2')
  await user.click(screen.getByRole('button', { name: 'Discard changes' }))
  expect(await screen.findByRole('group', { name: 'First event' })).toBeTruthy()
})

test('duplicates and deletes', async () => {
  const { world, user, router } = renderApp('/project/1/insights/insight2')
  await user.click(await screen.findByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Duplicate' }))
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'From visit to order (copy)' })).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/insights/')[0]).toMatchObject({ copy_of: 2 })
  expect(insights(world).items.at(-1)).toMatchObject({ tags: ['shop'], query: insights(world).items[1]?.query })

  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/insights'))
  expect(insights(world).items.at(-1)?.deleted).toBe(true)
  await waitFor(() => expect(screen.queryByText('From visit to order (copy)')).toBeNull())

  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByText('From visit to order (copy)')).toBeTruthy()
  expect(await screen.findByText('Insight restored')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull()
})

test('what is missing or wrong is said', async () => {
  const { world } = renderApp('/project/1/insights/gone')
  expect(await screen.findByText('This insight does not exist')).toBeTruthy()
  expect(world.requests.some(({ path }) => path.endsWith('/insights/viewed/'))).toBe(false)
})

test('a query with a mistake keeps the editor', async () => {
  renderApp('/project/1/insights/insight1', (world) => {
    queryAnswers(world).kinds.TrendsQuery = () => {
      throw fail(400, 'invalid_input', 'Formula 1 has a mistake.', 'query')
    }
  })
  expect(await screen.findByText('Formula 1 has a mistake.')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Add series' })).toBeTruthy()
})

test('results of SQL are rows, and old addresses still work', async () => {
  const { router } = renderApp('/project/1/insights/insight7/edit')
  expect(await screen.findByRole('cell', { name: '4210' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/insights/insight7')
})

test('SQL that was saved as a chart is a chart', async () => {
  renderApp('/project/1/insights/insight7', (world) => {
    const item = insights(world).items[6]
    if (item?.query) item.query = { ...item.query, display: 'ActionsBar' }
  })
  const chart = within(await screen.findByRole('figure', { name: 'Largest orders' }))
  expect(chart.getByRole('button', { name: 'Download as PNG' })).toBeTruthy()
})

test('trends as a box plot and as heat maps', async () => {
  const { world, user } = renderApp('/project/1/insights/insight1')
  const choose = async (name: string) => {
    await user.click(await screen.findByRole('combobox', { name: 'Chart' }))
    await user.click(await screen.findByRole('option', { name }))
  }
  const chart = async () => within(await screen.findByRole('figure', { name: 'Visits per day' }))
  expect((await chart()).getByRole('button', { name: 'Table' })).toBeTruthy()
  for (const [name, display] of [
    ['Hours of the week', 'CalendarHeatmap'],
    ['Periods by series', 'TwoDimensionalHeatmap'],
  ] as const) {
    await choose(name)
    await waitFor(() => expect(lastQuery(world)).toMatchObject({ trendsFilter: { display } }))
    // They are tables themselves.
    await waitFor(async () => expect((await chart()).queryByRole('button', { name: 'Table' })).toBeNull())
    expect((await chart()).getByRole('button', { name: 'Download as CSV' })).toBeTruthy()
  }
  await choose('Spread of a number')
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
  const { world, user } = renderApp('/project/1/insights/insight2')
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
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Save' }).disabled).toBe(true))
  expect(screen.queryByRole('textbox', { name: 'Expression that is counted' })).toBeNull()
})

test('retention with other periods, more events and amounts', async () => {
  const { world, user } = renderApp('/project/1/insights/insight3')
  const filter = () => lastQuery(world)?.retentionFilter as Record<string, unknown> | undefined
  const choose = async (box: string, name: string | RegExp) => {
    await user.click(await screen.findByRole('combobox', { name: box }))
    await user.click(await screen.findByRole('option', { name }))
  }
  await user.click(await screen.findByRole('switch', { name: 'Count who came back then or later' }))
  await user.click(screen.getByRole('switch', { name: 'Periods of different lengths' }))
  const lengths = screen.getByRole('textbox', { name: 'Lengths of the periods' })
  await user.clear(lengths)
  await user.type(lengths, '2, 5')
  expect(screen.getByText('Day 0, then day 1–2, 3–7.')).toBeTruthy()
  await waitFor(() => expect(filter()).toMatchObject({ cumulative: true, retentionCustomBrackets: [2, 5] }))
  await user.type(lengths, ', x')
  expect(screen.getByText(/Write whole numbers/)).toBeTruthy()

  // The server cannot do both.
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
  expect(await screen.findByText('$pageview → order placed')).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Clean addresses' }))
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
  const { world, user } = renderApp('/project/1/insights/insight2')
  const boxes = () => screen.findAllByRole('checkbox', { name: 'Optional' })
  const steps = () => lastQuery(world)?.series as Record<string, unknown>[]
  const before = (await boxes()).length
  await user.click((await boxes())[0]!)
  await waitFor(() => expect(steps()[1]).toMatchObject({ optionalInFunnel: true }))
  // The first step has no such choice.
  expect(steps()).toHaveLength(before + 1)
  await user.click((await boxes())[0]!)
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Save' }).disabled).toBe(true))
})

test('what goes with coming through a funnel', async () => {
  localStorage.clear()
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
  expect(await screen.findByText('$browser: not set')).toBeTruthy()
  expect(asked('FunnelCorrelationQuery').at(-1)).toMatchObject({ funnelCorrelationType: 'properties' })
})

test('names the looks from PostHog that are not drawn', async () => {
  renderApp('/project/1/insights/insight1', (world) => {
    const { source } = insights(world).items[0]!.query as unknown as { source: { trendsFilter?: object } }
    source.trendsFilter = { ...source.trendsFilter, annotationsStyle: 'lines', showConfidenceIntervals: false }
  })
  expect(await screen.findByText('One setting from PostHog without an effect here')).toBeTruthy()
  expect(screen.getByText('how annotations are drawn')).toBeTruthy()
})

test('finds lost looks deep in a SQL insight, and none that look the same', () => {
  const chart = (settings: object) => ({ kind: 'DataVisualizationNode', display: 'ActionsBar', source: { kind: 'HogQLQuery', query: 'SELECT 1' }, chartSettings: settings })
  const axis = (settings: object) => ({ yAxis: [{ column: 'n', settings }] })
  expect(lostLooks(chart(axis({ formatting: { suffix: '%' }, display: { label: 'Orders', excludeFromTotal: true } })))).toEqual(['total in the list of values at the pointer'])
  const byValue = { resultCustomizations: { a: { assignmentBy: 'value', customColor: '#123456' } } }
  expect(lostLooks(chart({ leftYAxisSettings: { scale: 'logarithmic' }, ...byValue }))).toEqual([])
  expect(lostLooks({ kind: 'TrendsQuery', trendsFilter: byValue })).toEqual(["a colour of one's own for a result"])
  const same = { ...axis({ formatting: { suffix: '', style: 'none' }, display: { trendLine: false } }), legendPosition: 'right', goalLines: [] }
  expect(lostLooks(chart(same))).toEqual([])
  expect(lostLooks({ ...chart({ heatmap: { nullLabel: '-', sortColumn: '' } }), tableSettings: { pinnedColumns: ['n'] } })).toEqual([
    'columns that stay in view',
    'settings of a heatmap',
  ])
  expect(lostLooks(chart({ legendPosition: 'right', barGap: 0.2 }))).toEqual([])
  expect(lostLooks(null)).toEqual([])
})

test('new insights start with what is usual in the project', async () => {
  const { user, world } = renderApp('/project/1/insights/new', (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  await waitFor(() => expect(lastQuery(world)).toMatchObject({ kind: 'TrendsQuery', filterTestAccounts: true }))
  const box = () => screen.getByRole<HTMLInputElement>('switch', { name: 'Leave out internal and test users' })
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
  await screen.findByRole('heading', { name: 'Visits per day' })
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
  expect(await screen.findByRole('button', { name: /^Note, .*Version 2 released; Winter sale$/ })).toBeTruthy()
  const before = sent(world, 'POST', '/api/environments/1/query/').length
  await user.click(screen.getByRole('button', { name: 'More looks' }))
  await user.click(screen.getByRole('combobox', { name: 'Which annotations' }))
  await user.click(await screen.findByRole('option', { name: 'Of the organisation' }))
  expect(await screen.findByRole('button', { name: /^Note, .*: Winter sale$/ })).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Show annotations' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: /^Note,/ })).toBeNull())
  expect(sent(world, 'POST', '/api/environments/1/query/')).toHaveLength(before)
})

test('Back from a person shows the list of people again, and a closed list stays closed', async () => {
  const { user, router } = renderApp('/project/1/insights/insight2')
  const list = () => screen.findByRole('dialog', { name: /Got lost/ })
  await user.click(await screen.findByRole('button', { name: 'What goes with success or failure?' }))
  await user.click(await screen.findByRole('button', { name: '260, got lost, payment failed' }))
  const address = router.state.location.href
  await user.click(await within(await list()).findByRole('link', { name: 'ada@example.com' }))
  await waitFor(() => expect(router.state.location.pathname).toContain('/persons/'))
  router.history.back()
  expect(await within(await list()).findByRole('link', { name: 'ada@example.com' })).toBeTruthy()
  // Opening it neither changed the address nor needs one more Back.
  expect(router.state.location.href).toBe(address)
  await user.click(within(await list()).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: /Got lost/ })).toBeNull())
  expect(router.state.location.state.people).toBeUndefined()
}, 20_000)
