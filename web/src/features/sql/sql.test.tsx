import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { insights } from '@/features/insights/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { makeInsight } from '@/features/insights/mock'

import { SqlCell } from './cell'
import { DEMO, sqlData } from './mock'

const at = (sql: string) => `/project/1/sql?q=${encodeURIComponent(sql)}`
const queries = (world: Parameters<typeof sent>[0]) => sent(world, 'POST', '/api/environments/1/query/')
const run = async (user: ReturnType<typeof renderApp>['user']) => user.click(await screen.findByRole('button', { name: 'Run' }))
/** Tables with a height only draw the rows that fit, and here nothing has a size. */
const rowCount = () => screen.getByRole('table', { name: 'Rows' }).getAttribute('aria-rowcount')

afterEach(() => {
  vi.restoreAllMocks()
})

test('a link opens a text without running it', async () => {
  const { user, world, router } = renderApp(at(DEMO.top))
  // The first test also loads the code of the page.
  await screen.findByLabelText('SQL', { selector: '[contenteditable]' }, { timeout: 20_000 })
  await waitFor(() => expect(router.state.location.href).toBe('/project/1/sql'))
  expect(screen.getByText('No result yet')).toBeTruthy()
  expect(queries(world)).toEqual([])
  await run(user)
  expect(await screen.findByText('3 rows, there are more')).toBeTruthy()
  expect(rowCount()).toBe('4')
  expect(queries(world)).toEqual([{ query: { kind: 'HogQLQuery', query: DEMO.top } }])
}, 30_000)

test('running the same text again asks for a new result', async () => {
  const { user, world } = renderApp(at(DEMO.top))
  await run(user)
  await screen.findByText('3 rows, there are more')
  await run(user)
  await waitFor(() => expect(queries(world)).toHaveLength(2))
  expect(queries(world)[1]).toMatchObject({ refresh: 'force_blocking' })
})

test('shows a mistake with its place', async () => {
  const { user } = renderApp(at('SELECT 1,\n  evnt FROM events'))
  expect(await screen.findByRole('button', { name: 'Line 2, column 3' })).toBeTruthy()
  expect(screen.getByText(/There is no column `evnt`\. Did you mean `event`\?/)).toBeTruthy()
  await waitFor(() => expect(document.querySelector('.cm-problem')?.textContent).toBe('evnt'))
  await run(user)
  expect(await screen.findByText('This query has a mistake')).toBeTruthy()
})

test('says up to which day there are exchange rates', async () => {
  renderApp(at("SELECT convertCurrency('EUR', 'USD', 1)"))
  expect(await screen.findByText(/^Exchange rates up to 2026-12-22/)).toBeTruthy()
  cleanup()
  renderApp(at(DEMO.top))
  await screen.findByText('No result yet')
  expect(screen.queryByText(/^Exchange rates/)).toBeNull()
})

test('stops a query', async () => {
  const { user } = renderApp(at(DEMO.slow))
  await run(user)
  await user.click(await screen.findByRole('button', { name: 'Stop' }))
  expect(await screen.findByText('Stopped')).toBeTruthy()
})

test('tabs keep their text, and a query goes on in the background', async () => {
  const { user, world } = renderApp(at(DEMO.slow))
  await run(user)
  await user.click(screen.getByRole('button', { name: 'New query' }))
  expect(await screen.findByText('No result yet')).toBeTruthy()
  const tabs = within(screen.getByRole('navigation', { name: 'Open queries' }))
  await user.click(tabs.getByRole('button', { name: 'Query 1' }))
  expect(await screen.findByText('1 row', {}, { timeout: 8000 })).toBeTruthy()
  expect(queries(world)).toHaveLength(1)
}, 15_000)

test('tabs are there after a reload', async () => {
  renderApp(at(DEMO.top))
  await screen.findByText('No result yet')
  await waitFor(() => expect(JSON.stringify({ ...localStorage })).toContain('ORDER BY total DESC'))
  cleanup()
  renderApp('/project/1/sql')
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toContain('ORDER BY total DESC'))
})

test('a variable has its default, and can be changed', async () => {
  const { user, world } = renderApp(at(DEMO.variable))
  const input = await screen.findByLabelText<HTMLInputElement>('Event name')
  expect(input.value).toBe('$pageview')
  await user.clear(input)
  await user.type(input, 'order placed{Enter}')
  await screen.findByText('1 row')
  const id = sqlData(world).variables.find(({ code_name }) => code_name === 'event_name')?.id ?? ''
  expect(queries(world)[0]).toMatchObject({ query: { variables: { [id]: { code_name: 'event_name', value: 'order placed' } } } })
})

test('a variable with several values from a query', async () => {
  const { user, world } = renderApp(at(DEMO.variable), (world) => {
    Object.assign(sqlData(world).variables.at(-1)!, { type: 'List', is_multi: true, values_query: DEMO.browsers, default_value: ['ch'] })
  })
  const input = await screen.findByRole('combobox', { name: 'Event name' })
  await screen.findByText('Chrome')
  await user.click(input)
  expect((await screen.findAllByRole('option')).map(({ textContent }) => textContent)).toEqual(['Chrome', 'Firefox'])
  await user.click(screen.getByRole('option', { name: 'Firefox' }))
  // The rest of the page cannot be reached while the list is open.
  await user.keyboard('{Escape}')
  await run(user)
  await waitFor(() => {
    const last = queries(world).at(-1) as { query: { variables?: object } }
    expect(Object.values(last.query.variables ?? {})).toMatchObject([{ code_name: 'event_name', value: ['ch', 'ff'] }])
  })
})

test('a date that moves can be read and changed', async () => {
  renderApp(at(DEMO.variable), (world) => {
    Object.assign(sqlData(world).variables.at(-1)!, { type: 'Date', default_value: '-7d' })
  })
  expect((await screen.findByLabelText<HTMLInputElement>('Event name')).value).toBe('-7d')
})

test('a new variable with choices from a query', async () => {
  const { user, world } = renderApp('/project/1/sql')
  await user.click(await screen.findByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'New variable' }))
  await user.type(await screen.findByLabelText('Name'), 'Browser')
  await user.click(screen.getByRole('combobox', { name: 'Type' }))
  await user.click(await screen.findByRole('option', { name: 'From a list' }))
  await user.click(screen.getByRole('switch', { name: 'Several values at once' }))
  await user.click(screen.getByRole('switch', { name: 'Choices from a query' }))
  await user.type(screen.getByLabelText('Query'), 'SELECT 1')
  await user.type(screen.getByLabelText('Default value'), 'a{Enter}b')
  await user.click(screen.getByRole('button', { name: 'Add variable' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/projects/1/insight_variables/')).toEqual([
    { name: 'Browser', type: 'List', default_value: ['a', 'b'], values: null, is_multi: true, values_query: 'SELECT 1' },
  ]))
})

test('a new variable is written into the text', async () => {
  const { user } = renderApp('/project/1/sql')
  await user.click(await screen.findByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'New variable' }))
  await user.type(await screen.findByLabelText('Name'), 'Event name')
  await user.click(screen.getByRole('button', { name: 'Add variable' }))
  expect(await screen.findByText('A variable with this name exists.')).toBeTruthy()
  await user.clear(screen.getByLabelText('Name'))
  await user.type(screen.getByLabelText('Name'), 'Plan')
  await user.click(screen.getByRole('button', { name: 'Add variable' }))
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toBe('{variables.plan}'))
})

test('filters are shown where the text uses them', async () => {
  const { user, world } = renderApp(at(DEMO.filtered))
  await user.click(await screen.findByRole('switch', { name: 'Leave out internal and test users' }))
  await run(user)
  await screen.findByText('1 row')
  expect(queries(world)[0]).toMatchObject({ query: { filters: { filterTestAccounts: true } } })
})

test('saves an insight, and then its changes', async () => {
  const { user, world } = renderApp(at(DEMO.top))
  await user.click(await screen.findByRole('button', { name: 'Save as insight' }))
  await user.type(await screen.findByLabelText('Name'), 'Top events')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByRole('button', { name: 'Close Top events' })
  expect(sqlData(world).insights.at(-1)).toMatchObject({
    name: 'Top events',
    query: { kind: 'DataVisualizationNode', display: 'ActionsTable', source: { kind: 'HogQLQuery', query: DEMO.top } },
  })
  const save = await screen.findByRole<HTMLButtonElement>('button', { name: 'Save' })
  expect(save.disabled).toBe(true)
  await user.click(screen.getByRole('combobox', { name: 'Show as' }))
  await user.click(await screen.findByRole('option', { name: 'Bar chart' }))
  await waitFor(() => expect(save.disabled).toBe(false))
  await user.click(save)
  await waitFor(() => expect(sqlData(world).insights.at(-1)?.query).toMatchObject({ display: 'ActionsBar' }))
})

test('opens an insight, and says when there is none', async () => {
  const query = { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: DEMO.top }, display: 'ActionsPie' }
  renderApp('/project/1/sql?insight=abc', (world) => {
    sqlData(world).insights.push(makeInsight(50, 'Shares', query, { short_id: 'abc' }))
  })
  expect(await screen.findByRole('button', { name: 'Close Shares' })).toBeTruthy()
  cleanup()
  renderApp('/project/1/sql?insight=gone')
  expect(await screen.findByText('This insight does not exist any more.')).toBeTruthy()
})

test('the history has what ran', async () => {
  const { user } = renderApp(at(DEMO.top))
  await run(user)
  await screen.findByText('3 rows, there are more')
  if (!screen.queryByRole('tab', { name: 'History' })) await user.click(screen.getByRole('button', { name: 'Tables and history' }))
  await user.click(await screen.findByRole('tab', { name: 'History' }))
  const list = within(await screen.findByRole('list', { name: 'Past queries' }))
  expect(list.getByText(DEMO.top)).toBeTruthy()
  expect(list.getByText('· 3 rows')).toBeTruthy()
})

test('the CSV has all rows and no formulas', async () => {
  const saved: Blob[] = []
  // The fake browser would leave the page.
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined)
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    saved.push(blob as Blob)
    return 'blob:x'
  })
  const { user } = renderApp(at(DEMO.top))
  await run(user)
  await screen.findByText('3 rows, there are more')
  await user.click(screen.getByRole('button', { name: 'Export' }))
  await user.click(await screen.findByRole('menuitem', { name: 'CSV' }))
  await waitFor(() => expect(saved).toHaveLength(1))
  expect((await saved[0]?.text())?.replace('\ufeff', '').split('\r\n')).toEqual([
    'event,total',
    '$pageview,4210',
    '"\'=HYPERLINK(""x"")",1800',
    'order placed,95',
  ])
})

test('someone without access sees why', async () => {
  const { user } = renderApp(at(DEMO.top), (world) => {
    world.intercept = ({ path }) => (path.endsWith('/query/') ? fail(403, 'permission_denied', 'No access.') : undefined)
  })
  await run(user)
  expect(await screen.findByText('You may not see this')).toBeTruthy()
})

test('another project has other tabs', async () => {
  const { router } = renderApp(at(DEMO.top))
  await screen.findByRole('button', { name: 'Close Query 1' })
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toContain('total'))
  await router.navigate({ to: '/project/$teamId/sql', params: { teamId: 2 }, search: {} })
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).not.toContain('total'))
})

test('draws links, and opens only pages of the web', () => {
  const link = (href: string) => ['__hx_tag', 'a', 'href', href, 'children', ['Open ', 'it']]
  render(
    <>
      <SqlCell value={link('https://example.com/a')} />
      <SqlCell value={link('javascript:alert(1)')} />
    </>,
  )
  expect(screen.getAllByRole('link').map((item) => item.getAttribute('href'))).toEqual(['https://example.com/a'])
  expect(screen.getAllByText('Open')).toHaveLength(2)
})

test('the page of an insight draws the chart that was picked here', async () => {
  const query = { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: DEMO.top }, display: 'ActionsBar' }
  renderApp('/project/1/insights/pages', (world) => {
    const [first] = insights(world).items
    if (first) Object.assign(first, { short_id: 'pages', query })
  })
  expect(await screen.findByRole('button', { name: 'Download as PNG' })).toBeTruthy()
  expect(screen.queryByRole('columnheader', { name: 'total' })).toBeNull()
})
