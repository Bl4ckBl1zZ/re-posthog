import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

import {
  asGroup,
  changeAt,
  type Condition,
  drops,
  type FilterNode,
  type Group,
  modeToSave,
  movePart,
  problemOf,
  pruned,
  readForm,
  toSettings,
  toText,
} from './event-filter'
import { starting } from './mock'

const PAGE = '/project/1/data-management/event-filtering'
const PROJECT = '/api/environments/1/'
const TRY = '/api/projects/1/event_filter/try/'

const name = (value: string): Condition => ({ type: 'condition', field: 'event_name', operator: 'exact', value })
const id = (value: string): Condition => ({ type: 'condition', field: 'distinct_id', operator: 'contains', value })
const any = (...children: FilterNode[]): Group => ({ type: 'or', children })
const all = (...children: FilterNode[]): Group => ({ type: 'and', children })
const event = (event_name: string, distinct_id = 'ann') => ({ event_name, distinct_id })

test('drops the same events as ingestion', () => {
  expect(drops(any(name('noise'), id('robot-')), event('sale', 'a robot-7'))).toBe(true)
  expect(drops(all(name('noise'), id('robot-')), event('noise'))).toBe(false)
  expect(drops({ type: 'not', child: name('noise') }, event('sale'))).toBe(true)
  // Nothing is never everything.
  expect(drops(all(), event('sale'))).toBe(false)
  expect(pruned({ type: 'not', child: any(all()) })).toBeNull()
  expect(pruned(any(all(), name('a')))).toEqual(any(name('a')))
})

test('parts move between groups, but not into themselves or too deep', () => {
  const tree = any(name('a'), name('b'), all(name('c')))
  // Down in the same group: before the one after the next.
  expect(movePart(tree, [0], [], 2)).toEqual(any(name('b'), name('a'), all(name('c'))))
  expect(movePart(tree, [1], [], 0)).toEqual(any(name('b'), name('a'), all(name('c'))))
  expect(movePart(tree, [0], [2], 1)).toEqual(any(name('b'), all(name('c'), name('a'))))
  expect(movePart(tree, [2, 0], [], 0)).toEqual(any(name('c'), name('a'), name('b'), all()))
  expect(movePart(tree, [2], [2], 0)).toBe(tree)
  const deep = any(all(any(all(any(name('x'))))), all(name('y')))
  expect(movePart(deep, [1], [0, 0, 0, 0], 0)).toBe(deep)
  // What a NOT turns around takes the NOT with it.
  expect(changeAt(any({ type: 'not', child: name('a') }, name('b')), [0, 'child'], () => null)).toEqual(any(name('b')))
})

test('the filter as the environment has it', () => {
  expect(readForm({})).toEqual({ mode: 'disabled', tree: any(), tests: [] })
  // One that came from PostHog has no draft.
  expect(readForm({ event_filter: name('a') })).toEqual({ mode: 'live', tree: asGroup(name('a')), tests: [] })
  const tests = [{ ...event('a'), expected_result: 'ingest' as const }]
  const form = { mode: 'dry_run' as const, tree: any(name('a')), tests }
  const stored = toSettings(form)
  expect(stored.event_filter).toBeNull()
  expect(readForm(stored)).toEqual(form)
  expect(readForm({ event_filter_draft: { mode: 'live', filter: { type: 'or', children: [{ type: 'x' }] } } })).toEqual({ mode: 'disabled', tree: any(), tests: [] })
  // A test that fails keeps it from going live.
  expect(modeToSave({ ...form, mode: 'live' })).toBe('dry_run')
  expect(modeToSave({ ...form, mode: 'live', tests: [] })).toBe('live')
  expect(problemOf({ ...form, tree: any(name(' ')) })).toBe('Give each condition a value')
  expect(problemOf({ mode: 'disabled', tree: any(), tests: [] })).toBeUndefined()
  expect(problemOf({ mode: 'live', tree: any(), tests: [] })).toBe('Add at least one condition')
  expect(toText(any(name('a'), { type: 'not', child: id('b') }))).toBe('ANY of\n  event name = "a"\n  NOT\n    distinct ID contains "b"')
})

test('a filter is made, and only goes live once somebody has seen what it costs', async () => {
  const { user, world } = renderApp(PAGE)
  await screen.findByText('Filter is disabled')
  await user.click(screen.getByRole('button', { name: 'Add condition' }))
  await user.click(screen.getByRole('radio', { name: 'Live' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('Enter a value')).toBeTruthy()
  await user.type(within(screen.getByRole('group', { name: 'Condition 1' })).getByLabelText('Value'), 'health check')
  const numbers = within(screen.getByRole('region', { name: 'Would be dropped' }))
  expect(await numbers.findByText('health check')).toBeTruthy()
  expect(numbers.getByText(/of 1,000 events \(5%\)/)).toBeTruthy()

  await user.click(screen.getByRole('button', { name: 'Save' }))
  let dialog = within(await screen.findByRole('dialog', { name: 'Turn the filter on?' }))
  expect(await dialog.findByText('50 of 50')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Cancel' }))
  expect(sent(world, 'PATCH', PROJECT)).toEqual([])

  await user.click(screen.getByRole('button', { name: 'Save' }))
  dialog = within(await screen.findByRole('dialog', { name: 'Turn the filter on?' }))
  const confirm = dialog.getByRole('button', { name: 'Drop these events' })
  await waitFor(() => expect(confirm.getAttribute('aria-disabled')).not.toBe('true'))
  await user.click(confirm)
  await screen.findByText('Event filter saved')
  const filter = any(name('health check'))
  expect(sent(world, 'PATCH', PROJECT)).toEqual([
    { settings: { event_filter: filter, event_filter_draft: { mode: 'live', filter, test_cases: [] } } },
  ])
  expect(screen.getByText('Filter is active')).toBeTruthy()
  expect(sent(world, 'POST', TRY).at(-1)).toEqual({ filter })
})

test('turning it off or to a dry run loses nothing, so nobody is asked', async () => {
  const { user, world } = renderApp(PAGE, (start) => void (starting(start).environment = { settings: { event_filter: name('noise') } }))
  await screen.findByText('Filter is active')
  await user.click(screen.getByRole('radio', { name: 'Dry run' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('Event filter saved')
  const filter = any(name('noise'))
  expect(sent(world, 'PATCH', PROJECT)).toEqual([
    { settings: { event_filter: null, event_filter_draft: { mode: 'dry_run', filter, test_cases: [] } } },
  ])
})

test('a change of a live filter asks too, also when nobody can count', async () => {
  const { user, world } = renderApp(PAGE, (start) => {
    starting(start).environment = { settings: { event_filter: name('noise') } }
    start.intercept = ({ path }) => (path === TRY ? fail(503, 'unavailable', 'Counting took too long.') : undefined)
  })
  await user.type(await screen.findByLabelText('Value'), 's')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Change what is dropped?' }))
  await dialog.findByText(/It is not known how many events this would drop/)
  await user.click(dialog.getByRole('button', { name: 'Drop these events' }))
  await screen.findByText('Event filter saved')
  expect(sent(world, 'PATCH', PROJECT)).toMatchObject([{ settings: { event_filter: any(name('noises')) } }])
})

test('test cases say what would happen, and keep a filter from going live', async () => {
  const { user, world } = renderApp(PAGE, (start) => void (starting(start).environment = { settings: { event_filter: name('noise') } }))
  await user.click(await screen.findByRole('button', { name: 'Add test case' }))
  const row = within(within(screen.getByRole('list', { name: 'Test cases' })).getByRole('listitem'))
  await user.type(row.getByLabelText('Event'), 'sale')
  expect(row.getByText('Fail (would ingest)')).toBeTruthy()
  expect(screen.getByText('Test cases fail, so it will be saved as a dry run')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('The filter is in dry run')
  expect(sent(world, 'PATCH', PROJECT)).toMatchObject([{ settings: { event_filter: null, event_filter_draft: { mode: 'dry_run' } } }])
  expect(screen.getByText('Filter is in dry run')).toBeTruthy()
})

test('groups are nested, turned around, and moved with the keys', async () => {
  const { user } = renderApp(PAGE, (start) => void (starting(start).environment = { settings: { event_filter: any(name('a'), name('b')) } }))
  const values = () => screen.getAllByLabelText<HTMLInputElement>('Value').map(({ value }) => value)
  await screen.findByRole('group', { name: 'Condition 2' })
  fireEvent.keyDown(screen.getByRole('button', { name: 'Move part 1' }), { key: 'ArrowDown' })
  expect(values()).toEqual(['b', 'a'])
  await user.click(screen.getByRole('button', { name: 'Add group' }))
  const group = within(screen.getByRole('group', { name: 'Group 3' }))
  await user.type(group.getByLabelText('Value'), 'c')
  await user.click(group.getByRole('button', { name: 'Negate' }))
  expect(screen.getByRole('button', { name: 'Remove NOT' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Show as text' }))
  expect(await screen.findByText(/NOT\s+ALL of\s+event name = "c"/)).toBeTruthy()
  await user.keyboard('{Escape}')
  await user.click(await screen.findByRole('button', { name: 'Remove condition 1' }))
  expect(values()).toEqual(['a', 'c'])
})

test('members see the filter, but cannot change it', async () => {
  renderApp(PAGE, (start) => {
    setLevel(start, 1)
    starting(start).environment = { settings: { event_filter: name('noise') } }
  })
  await screen.findByText('Only administrators can change the filter.')
  expect(screen.getByLabelText('Value')).toHaveProperty('disabled', true)
  expect(screen.queryByRole('button', { name: 'Save' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Add condition' })).toBeNull()
})

test('the setting about old events leads to the filter', async () => {
  const { user, router } = renderApp('/project/1/settings/project', (start) => void (starting(start).environment = { settings: { event_filter: any(name('a'), name('b')) } }))
  expect(await screen.findByText('A filter with 2 conditions drops events when they arrive.')).toBeTruthy()
  await user.click(screen.getByRole('link', { name: 'Event ingestion filtering' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(PAGE))
  await router.navigate({ to: '/project/$teamId/$', params: { teamId: 1, _splat: 'event-filtering' } })
  await waitFor(() => expect(router.state.location.pathname).toBe(PAGE))
})
