import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { insights, makeInsight } from '@/features/insights/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { SqlCell } from './cell'
import { DEMO, sqlData } from './mock'

const at = (sql: string) => `/project/1/sql?q=${encodeURIComponent(sql)}`
const queries = (world: Parameters<typeof sent>[0]) => sent(world, 'POST', '/api/environments/1/query/')
const run = async (user: ReturnType<typeof renderApp>['user']) => user.click(await screen.findByRole('button', { name: 'Run' }))
/** Tables with a height only draw the rows that fit, and here nothing has a size. */
const rowCount = () => screen.getByRole('table', { name: 'Rows' }).getAttribute('aria-rowcount')

beforeEach(() => {
  // Browsers tell about a new selection a moment later, happy-dom at once, in the middle of an update of the editor.
  const dispatch = document.dispatchEvent.bind(document)
  let isTold = false
  vi.spyOn(document, 'dispatchEvent').mockImplementation((event) => {
    if (event.type !== 'selectionchange') return dispatch(event)
    // The editor may set the same selection again, which is no change.
    if (isTold) return true
    isTold = true
    queueMicrotask(() => {
      dispatch(event)
      isTold = false
    })
    return true
  })
})
afterEach(() => {
  vi.restoreAllMocks()
})

test('a link opens a text without running it', async () => {
  const { user, world, router } = renderApp(at(DEMO.top))
  // The first test also loads the code of the page.
  await screen.findByLabelText('SQL', { selector: '[contenteditable]' }, { timeout: 20_000 })
  // Its text moves behind the `#`, which no server sees.
  await waitFor(() => expect(router.history.location.href).toBe(`/project/1/sql#q=${encodeURIComponent(DEMO.top)}`))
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
  await user.click(await screen.findByRole('button', { name: 'Cancel' }))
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

test('a link to a new query opens an empty tab, once', async () => {
  renderApp(at(DEMO.top))
  await screen.findByText('No result yet')
  await waitFor(() => expect(JSON.stringify({ ...localStorage })).toContain('ORDER BY total DESC'))
  cleanup()
  const { router } = renderApp('/project/1/sql?new=true')
  expect(await screen.findByRole('button', { name: 'Close Query 2' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Close Query 1' })).toBeTruthy()
  await waitFor(() => expect(router.history.location.href).toBe('/project/1/sql'))
  // The open one is empty already.
  await router.navigate({ to: '/project/$teamId/sql', params: { teamId: 1 }, search: { new: true } })
  await waitFor(() => expect(router.history.location.href).toBe('/project/1/sql'))
  expect(screen.queryByRole('button', { name: 'Close Query 3' })).toBeNull()
})

/** Opens the menu with the variables, and the fields of one that the text uses. */
async function openVariable({ user }: ReturnType<typeof renderApp>, name: string) {
  await user.click(await screen.findByRole('button', { name: /^Variables/ }))
  await user.click(await screen.findByRole('button', { name: new RegExp(`^${name}`) }))
}

test('a variable has its default, and can be changed', async () => {
  const app = renderApp(at(DEMO.variable))
  const { user, world } = app
  await openVariable(app, 'Event name')
  const input = await screen.findByLabelText<HTMLInputElement>('Event name')
  expect(input.value).toBe('$pageview')
  await user.clear(input)
  await user.type(input, 'order placed{Enter}')
  await screen.findByText('1 row')
  const id = sqlData(world).variables.find(({ code_name }) => code_name === 'event_name')?.id ?? ''
  expect(queries(world)[0]).toMatchObject({ query: { variables: { [id]: { code_name: 'event_name', value: 'order placed' } } } })
})

test('a variable with several values from a query', async () => {
  const app = renderApp(at(DEMO.variable), (world) => {
    Object.assign(sqlData(world).variables.at(-1)!, { type: 'List', is_multi: true, values_query: DEMO.browsers, default_value: ['ch'] })
  })
  const { user, world } = app
  await openVariable(app, 'Event name')
  const input = await screen.findByRole('combobox', { name: 'Event name' })
  await screen.findByText('Chrome')
  await user.click(input)
  expect((await screen.findAllByRole('option')).map(({ textContent }) => textContent)).toEqual(['Chrome', 'Firefox'])
  await user.click(screen.getByRole('option', { name: 'Firefox' }))
  // The list first, and then the menu.
  await user.keyboard('{Escape}')
  await user.keyboard('{Escape}')
  await run(user)
  await waitFor(() => {
    const last = queries(world).at(-1) as { query: { variables?: object } }
    expect(Object.values(last.query.variables ?? {})).toMatchObject([{ code_name: 'event_name', value: ['ch', 'ff'] }])
  })
})

test('a date that moves can be read and changed', async () => {
  const app = renderApp(at(DEMO.variable), (world) => {
    Object.assign(sqlData(world).variables.at(-1)!, { type: 'Date', default_value: '-7d' })
  })
  await openVariable(app, 'Event name')
  expect((await screen.findByLabelText<HTMLInputElement>('Event name')).value).toBe('-7d')
})

async function newVariable({ user }: ReturnType<typeof renderApp>, type: string) {
  await user.click(await screen.findByRole('button', { name: /^Variables/ }))
  await user.click(await screen.findByRole('button', { name: 'New variable' }))
  await user.click(await screen.findByRole('menuitem', { name: type }))
  return within(await screen.findByRole('dialog', { name: `New ${type} variable` }))
}

test('a new variable with choices from a query', async () => {
  const app = renderApp('/project/1/sql')
  const { user, world } = app
  const dialog = await newVariable(app, 'List')
  await user.type(dialog.getByLabelText('Name'), 'Browser')
  await user.click(dialog.getByRole('switch', { name: 'Allow multiple selections' }))
  await user.click(dialog.getByRole('combobox', { name: 'Options source' }))
  await user.click(await screen.findByRole('option', { name: 'HogQL query' }))
  await user.type(dialog.getByLabelText('Options query'), 'SELECT 1')
  await user.type(dialog.getByLabelText('Default value'), 'a{Enter}b')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'POST', '/api/projects/1/insight_variables/')).toEqual([
    { name: 'Browser', type: 'List', default_value: ['a', 'b'], values: null, is_multi: true, values_query: 'SELECT 1' },
  ]))
})

test('a new variable is written into the text', async () => {
  const app = renderApp('/project/1/sql')
  const { user } = app
  const dialog = await newVariable(app, 'String')
  await user.type(dialog.getByLabelText('Name'), 'Event name')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('A variable with this name exists.')).toBeTruthy()
  await user.clear(dialog.getByLabelText('Name'))
  await user.type(dialog.getByLabelText('Name'), 'Plan')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toBe('{variables.plan}'))
})

test('a variable is changed and deleted from the editor', async () => {
  const app = renderApp(at(DEMO.variable))
  const { user, world } = app
  await openVariable(app, 'Event name')
  await user.click(screen.getByRole('button', { name: 'Modify variable' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Editing Event name' }))
  await user.clear(dialog.getByLabelText('Default value'))
  await user.type(dialog.getByLabelText('Default value'), 'signed up')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sqlData(world).variables.at(-1)?.default_value).toBe('signed up'))
  await openVariable(app, 'Event name')
  await user.click(await screen.findByRole('button', { name: 'Modify variable' }))
  await user.click(await screen.findByRole('button', { name: 'Delete variable' }))
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(sqlData(world).variables.some(({ code_name }) => code_name === 'event_name')).toBe(false))
})

test('a change of the filters runs the query again', async () => {
  const { user, world } = renderApp(at(DEMO.filtered))
  await run(user)
  await screen.findByText('1 row')
  await user.click(screen.getByRole('button', { name: /^Filters/ }))
  await user.click(await screen.findByRole('switch', { name: 'Filter out internal and test users' }))
  await waitFor(() => expect(queries(world)).toHaveLength(2))
  expect(queries(world)[1]).toMatchObject({ query: { filters: { filterTestAccounts: true } } })
})

test('filters that the text does not use say so', async () => {
  const { user, world } = renderApp(at(DEMO.top))
  await user.click(await screen.findByRole('button', { name: /^Filters/ }))
  await user.click(await screen.findByRole('switch', { name: 'Filter out internal and test users' }))
  // Beside the filters, and below the bar.
  expect((await screen.findAllByText(/These filters do nothing yet/)).length).toBeGreaterThan(0)
  expect(queries(world)).toEqual([])
})

test('only the statement at the cursor runs', async () => {
  // Coming from an address, the cursor is at the end.
  const { user, world } = renderApp(at(`SELECT evnt;\n${DEMO.top};\n`))
  await run(user)
  await screen.findByText('3 rows, there are more')
  expect(queries(world)).toEqual([{ query: { kind: 'HogQLQuery', query: DEMO.top } }])
})

test('a new insight is shown with its result, and opened', async () => {
  const { user, world, router } = renderApp(at(DEMO.top))
  await run(user)
  await screen.findByText('3 rows, there are more')
  await user.click(screen.getByRole('button', { name: 'Save as' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Insight' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Save as new insight' }))
  expect(dialog.getByRole('cell', { name: 'order placed' })).toBeTruthy()
  await user.type(dialog.getByLabelText('Name'), 'Top events')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/project\/1\/insights\//))
  expect(sqlData(world).insights.find(({ name }) => name === 'Top events')).toMatchObject({
    name: 'Top events',
    query: { kind: 'DataVisualizationNode', display: 'ActionsTable', source: { kind: 'HogQLQuery', query: DEMO.top } },
  })
})

test('an insight for a dashboard goes back there', async () => {
  const { user, world, router } = renderApp(`${at(DEMO.top)}&dashboard=1`)
  await user.click(await screen.findByRole('button', { name: 'Save as' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Insight' }))
  await user.type(await screen.findByLabelText('Name'), 'Top events')
  await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard/1'))
  expect(sent(world, 'POST', '/api/projects/1/insights/')).toMatchObject([{ dashboards: [1] }])
})

const TOP = { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: DEMO.top }, display: 'ActionsTable' }

test('changes of an insight are saved after a question, or thrown away', async () => {
  const { user, world } = renderApp('/project/1/sql?insight=abc', (world) => {
    sqlData(world).insights.push(makeInsight(50, 'Top', TOP, { short_id: 'abc' }))
  })
  const stored = () => sqlData(world).insights.find(({ short_id }) => short_id === 'abc')?.query as unknown as typeof TOP
  const button = await screen.findByRole<HTMLButtonElement>('button', { name: 'Update insight' })
  expect(button.disabled).toBe(true)
  const editor = await screen.findByLabelText('SQL', { selector: '[contenteditable]' })
  await user.click(editor)
  await user.type(editor, ' LIMIT 5')
  await waitFor(() => expect(button.disabled).toBe(false))
  expect(screen.getByText('Edited')).toBeTruthy()

  await user.click(button)
  await user.click(await screen.findByRole('button', { name: 'Save anyway' }))
  await waitFor(() => expect(stored().source.query).toContain('LIMIT 5'))

  await user.click(editor)
  await user.type(editor, '0')
  await user.click(await screen.findByRole('button', { name: 'Discard changes' }))
  expect(await screen.findByRole('group', { name: 'Changes' })).toBeTruthy()
  await user.click(screen.getAllByRole('button', { name: 'Discard changes' }).at(-1)!)
  await waitFor(() => expect(screen.queryByText('Edited')).toBeNull())
})

test('a saved insight is among the recent things', async () => {
  const { world } = renderApp('/project/1/sql?insight=abc', (world) => {
    sqlData(world).insights.push(makeInsight(50, 'Top', TOP, { short_id: 'abc' }))
  })
  const thing = { type: 'insight', ref: 'abc', name: 'Top', href: 'insights/abc' }
  await waitFor(() => expect(sent(world, 'POST', '/api/projects/1/recent/')).toEqual([thing]))
  // PostHog's editor has no star and no folder.
  expect(screen.queryByRole('button', { name: 'Add to starred' })).toBeNull()
})

test('an older version is compared and brought back', async () => {
  const { user } = renderApp('/project/1/sql?insight=abc', (world) => {
    const { insights, versions } = sqlData(world)
    insights.push(makeInsight(50, 'Top', TOP, { short_id: 'abc' }))
    const user = { first_name: 'Robin', email: 'robin@example.com' }
    versions.abc = [
      { id: '2', sql: DEMO.top, created_at: '2026-12-20T10:00:00Z', user },
      { id: '1', sql: 'SELECT 1', created_at: '2026-12-19T10:00:00Z', user: null },
    ]
  })
  await user.click(await screen.findByRole('button', { name: 'History' }))
  const list = within(await screen.findByRole('list', { name: 'Versions' }))
  expect(list.getByText('Current version')).toBeTruthy()
  await user.click(list.getByRole('button', { name: 'Changes of version 2' }))
  expect(list.getByText('Changes compared to the previous version')).toBeTruthy()
  await user.click(list.getByRole('button', { name: 'Restore' }))
  await user.click(await screen.findByRole('button', { name: 'Accept' }))
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toBe('SELECT 1'))
  expect(screen.getByText('Edited')).toBeTruthy()
})

test('rows and chart are beside each other', async () => {
  const { user } = renderApp(at(DEMO.top))
  await run(user)
  await screen.findByText('3 rows, there are more')
  expect(screen.queryByRole('combobox', { name: 'Show as' })).toBeNull()
  await user.click(screen.getByRole('tab', { name: 'Visualization' }))
  expect(await screen.findByRole('combobox', { name: 'Show as' })).toBeTruthy()
  expect(screen.queryByRole('table', { name: 'Rows' })).toBeNull()
  await user.click(screen.getByRole('button', { name: /^Split view/ }))
  expect(screen.getByRole('combobox', { name: 'Show as' })).toBeTruthy()
  expect(screen.getByRole('table', { name: 'Rows' })).toBeTruthy()
  await user.click(screen.getByRole('combobox', { name: 'Show as' }))
  expect((await screen.findByRole('option', { name: /^Scatter plot/ })).getAttribute('aria-disabled')).toBe('true')
})

test('settings of the axes and goal lines are stored in the words of PostHog', async () => {
  const { user, world } = renderApp('/project/1/sql?insight=abc', (world) => {
    const chart = { ...TOP, display: 'ActionsBar' }
    sqlData(world).insights.push(makeInsight(50, 'Top', chart, { short_id: 'abc' }))
  })
  await screen.findByRole('button', { name: 'Update insight' })
  await run(user)
  await user.click(await screen.findByRole('tab', { name: 'Visualization' }))
  await user.click(await screen.findByRole('tab', { name: 'Display' }))
  await user.click(screen.getByRole('switch', { name: 'Show total row' }))
  await user.click(screen.getByText('X-axis'))
  // Both sides have one, and so has the bottom: the first is that of the X-axis.
  await user.click(screen.getAllByRole('switch', { name: 'Show border', hidden: true })[0]!)
  await user.click(screen.getByText('Goal lines'))
  await user.click(screen.getByRole('button', { name: 'Add goal line' }))
  await user.click(screen.getByRole('button', { name: 'Settings of goal line 1' }))
  await user.click(await screen.findByRole('switch', { name: 'Show label' }))
  await user.keyboard('{Escape}')
  await user.click(screen.getByRole('button', { name: 'Update insight' }))
  await waitFor(() =>
    expect(sqlData(world).insights.find(({ short_id }) => short_id === 'abc')?.query).toMatchObject({ chartSettings: { showTotalRow: false, showXAxisBorder: false, goalLines: [{ label: 'Q4 Goal', value: 2035, displayLabel: false }] } }),
  )
})

test('the rows are copied', async () => {
  vi.stubGlobal('isSecureContext', true)
  const { user } = renderApp(at(DEMO.top))
  await run(user)
  await screen.findByText('3 rows, there are more')
  await user.click(screen.getByRole('button', { name: 'Copy' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Markdown' }))
  expect(await screen.findByText('Copied 3 rows as Markdown')).toBeTruthy()
})

test('a table has a query, and opens to show its columns', async () => {
  localStorage.setItem('sql-tree', 'true')
  const { user, world } = renderApp('/project/1/sql')
  await user.click(await screen.findByRole('button', { name: 'events' }))
  expect(await screen.findByRole('button', { name: /^distinct_id/ })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'More for events' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Query' }))
  await waitFor(() => expect(document.querySelector('.cm-content')?.textContent).toBe('SELECT * FROM events LIMIT 100'))
  expect(queries(world)).toEqual([])
})

test('the page of the variables lists, finds and deletes them', async () => {
  const { user, world } = renderApp('/project/1/data-management/variables')
  const row = await screen.findByRole('row', { name: /Event name/ })
  expect(within(row).getByText('{variables.event_name}')).toBeTruthy()
  await user.type(screen.getByLabelText('Search variables'), 'nothing like it')
  expect(await screen.findByText('No matching variables')).toBeTruthy()
  await user.clear(screen.getByLabelText('Search variables'))
  await user.click(await screen.findByRole('button', { name: 'Delete Event name' }))
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(sqlData(world).variables.some(({ code_name }) => code_name === 'event_name')).toBe(false))
})

test('a link opens the dialog for a new variable, which leaves the address when it is closed', async () => {
  const { user, router } = renderApp('/project/1/data-management/variables?new=true')
  await screen.findByRole('dialog', { name: 'New String variable' })
  await user.keyboard('{Escape}')
  await waitFor(() => expect(router.state.location.href).toBe('/project/1/data-management/variables'))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('the page of one variable shows who uses it', async () => {
  const id = '0195dddd-0000-7000-8000-000000000001'
  const { user, world } = renderApp(`/project/1/data-management/variables/${id}`, (world) => {
    const source = { kind: 'HogQLQuery', query: DEMO.variable, variables: { [id]: { variableId: id, code_name: 'event_name', value: 'a' } } }
    sqlData(world).insights.push(makeInsight(50, 'With a variable', { kind: 'DataVisualizationNode', source }, { short_id: 'abc' }))
  })
  expect(await screen.findByRole('link', { name: 'With a variable' })).toBeTruthy()
  const save = screen.getByRole<HTMLButtonElement>('button', { name: 'Save' })
  expect(save.disabled).toBe(true)
  await user.clear(screen.getByLabelText('Name'))
  await user.type(screen.getByLabelText('Name'), 'Name of event')
  await user.click(save)
  // The name in SQL stays, or the insight would no longer work.
  await waitFor(() => expect(sqlData(world).variables.at(-1)).toMatchObject({ name: 'Name of event', code_name: 'event_name' }))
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
  const isClosed = screen.queryByRole('button', { name: 'Expand database schema panel' })
  if (isClosed) await user.click(isClosed)
  await user.click(await screen.findByRole('button', { name: 'Past runs' }))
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
  expect(await screen.findByRole('figure', { name: 'Visits per day' })).toBeTruthy()
  expect(screen.queryByRole('columnheader', { name: 'total' })).toBeNull()
})
