import { act, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { traceIdOf } from './exception-card'
import { intervalOf } from './insights-page'
import { ticketName } from './issue-panel'
import { commitUrl } from './releases'
import { scopeOf } from './scope-bar'
import { readExceptions, stackText } from './stack'
import { messagePattern, similarFilters } from './suppress-dialog'
import { readSteps } from './timeline'

const LIST = '/project/1/error_tracking'
const API = '/api/projects/1/error_tracking'
const FIRST = '0195eeee-0000-7000-8000-000000000001'
const SECOND = '0195eeee-0000-7000-8000-000000000002'
const EVENT = (index: number) => `0195dddd-0000-7000-8000-${String(index).padStart(12, '0')}`

/** The row of an issue in the list. */
const rowOf = async (name: string) => {
  const row = (await screen.findByRole('link', { name })).closest('tr')
  if (!row) throw new Error(`${name} is in no row`)
  return within(row)
}

// --- List ----------------------------------------------------------------------------

test('changes status, severity and assignee in the row', async () => {
  const { user, world } = renderApp(LIST)
  const row = await rowOf('TimeoutError')
  await user.click(row.getByRole('button', { name: 'Severity: No severity' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Low' }))
  await waitFor(async () => expect((await rowOf('TimeoutError')).getByRole('button', { name: 'Severity: Low' })).toBeTruthy())
  await user.click((await rowOf('TimeoutError')).getByRole('button', { name: 'Status: Active' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Resolved' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'TimeoutError' })).toBeNull())
  expect(sent(world, 'POST', `${API}/issues/bulk`)).toEqual([
    { action: 'set_severity', ids: [SECOND], severity: 'low' },
    { action: 'set_status', ids: [SECOND], status: 'resolved' },
  ])
})

test('changes all selected issues at once', async () => {
  const { user, world } = renderApp(LIST)
  await user.click((await rowOf('TypeError')).getByRole('checkbox'))
  await user.click((await rowOf('TimeoutError')).getByRole('checkbox'))
  await user.click(screen.getByRole('combobox', { name: 'Mark as' }))
  await user.click(await screen.findByRole('option', { name: 'Resolved' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'TypeError' })).toBeNull())
  expect(sent(world, 'POST', `${API}/issues/bulk`)).toEqual([{ action: 'set_status', ids: [FIRST, SECOND], status: 'resolved' }])
})

test('merges into the oldest issue', async () => {
  const { user, world } = renderApp(LIST)
  await user.click((await rowOf('TimeoutError')).getByRole('checkbox'))
  expect(screen.getByRole('button', { name: 'Merge' })).toHaveProperty('disabled', true)
  await user.click((await rowOf('TypeError')).getByRole('checkbox'))
  await user.click(screen.getByRole('button', { name: 'Merge' }))
  await user.click(await screen.findByRole('button', { name: 'Merge issues' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'TimeoutError' })).toBeNull())
  expect(sent(world, 'POST', `${API}/issues/${FIRST}/merge`)).toEqual([{ ids: [SECOND] }])
})

test('hides issues from the list, in the address, and brings them back', async () => {
  const { user, router } = renderApp(LIST)
  await user.click((await rowOf('TypeError')).getByRole('checkbox'))
  await user.click(screen.getByRole('button', { name: 'Hide from search' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'TypeError' })).toBeNull())
  expect(router.state.location.search).toMatchObject({ hide: FIRST })
  await user.click(screen.getByRole('button', { name: 'Show again' }))
  expect(await screen.findByRole('link', { name: 'TypeError' })).toBeTruthy()
})

test('the address holds what the list shows', async () => {
  const { user, world, router } = renderApp(`${LIST}?status=all&assignee=2`)
  await screen.findByRole('link', { name: 'TimeoutError' })
  expect(screen.queryByRole('link', { name: 'TypeError' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Sort: Last seen, descending' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Users' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ order: 'users', status: 'all' }))
  await waitFor(() =>
    expect(sent(world, 'POST', `${API}/issues/query`).at(-1)).toMatchObject({ order_by: 'users', status: null, assignee: 2 }),
  )
})

test('the way back from an issue has the filters of the list', async () => {
  const { user, router } = renderApp(`${LIST}?severity=high`)
  await user.click(await screen.findByRole('link', { name: 'TypeError' }))
  // The list has a link with this name as well.
  await screen.findByRole('list', { name: 'Exceptions' })
  await user.click(screen.getByRole('link', { name: 'Issues' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(LIST))
  expect(router.state.location.search).toMatchObject({ severity: 'high' })
})

test('the search box and the address hold the same text', async () => {
  const { user, router } = renderApp(`${LIST}?search=TypeError`)
  await screen.findByRole('link', { name: 'TypeError' })
  const box = screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search issues' })
  expect(box.value).toBe('TypeError')
  await user.clear(box)
  await user.type(box, 'Timeout')
  await waitFor(() => expect(router.state.location.search).toMatchObject({ search: 'Timeout' }))
  await act(() => router.navigate({ to: LIST, search: { search: 'Type' } } as never))
  await waitFor(() => expect(box.value).toBe('Type'))
})

test('finds issues by severity and by tag', async () => {
  renderApp(`${LIST}?severity=high&tag=cart`)
  expect(await screen.findByRole('link', { name: 'TypeError' })).toBeTruthy()
  expect(screen.queryByRole('link', { name: 'TimeoutError' })).toBeNull()
})

test('shows errors of the server', async () => {
  renderApp(LIST, (world) => {
    world.intercept = ({ path }) =>
      path.endsWith('/issues/query') ? fail(400, 'invalid_input', 'That range is too long.') : undefined
  })
  expect(await screen.findByText('That range is too long.')).toBeTruthy()
})

// --- Issue ---------------------------------------------------------------------------

test('shows the stack with the place of the error first, and its code', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}`)
  const stack = await screen.findByRole('region', { name: 'TypeError' })
  expect(within(stack).getAllByRole('listitem').map((item) => item.textContent)[0]).toContain('total')
  expect(within(stack).queryByText('renderWithHooks')).toBeNull()
  expect((await screen.findByRole('region', { name: 'Code around line 42' })).textContent).toContain('item.price')
  await user.click(screen.getByRole('switch', { name: 'Show frames of libraries' }))
  expect(within(stack).getByText('renderWithHooks')).toBeTruthy()
})

test('changes status and severity of an issue, and opens it again', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Severity: High' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Critical' }))
  expect(await screen.findByRole('button', { name: 'Severity: Critical' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Resolve' }))
  expect(await screen.findByRole('button', { name: 'Status: Resolved' })).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: 'Reopen' }))
  expect(await screen.findByRole('button', { name: 'Status: Active' })).toBeTruthy()
})

test('the address names the exception and its tab', async () => {
  const { user, router } = renderApp(`${LIST}/${FIRST}`)
  const list = await screen.findByRole('list', { name: 'Exceptions' })
  await user.click(within(list).getAllByRole('button', { name: 'TypeError' })[2]!)
  await waitFor(() => expect(router.state.location.search).toMatchObject({ event: EVENT(2) }))
  await user.click(screen.getByRole('tab', { name: 'Properties' }))
  expect(router.state.location.search).toMatchObject({ event: EVENT(2), tab: 'properties' })
  const card = screen.getByRole('region', { name: 'Exception' })
  expect(await within(card).findByText('https://shop.example.com/cart')).toBeTruthy()
  await user.type(within(card).getByRole('searchbox', { name: 'Filter properties' }), 'plan')
  await waitFor(() => expect(within(card).queryByText('https://shop.example.com/cart')).toBeNull())
  expect(within(card).getByText('free')).toBeTruthy()
})

test('a link opens an exception that is not on the first page', async () => {
  const { world } = renderApp(`${LIST}/${FIRST}?event=${EVENT(9)}&at=2026-12-22T08:30:00.000Z&tab=recording`)
  // An odd one has no recording.
  expect(await screen.findByText('No recording')).toBeTruthy()
  const asked = sent(world, 'POST', `${API}/issues/${FIRST}/events`) as { uuid?: string; date_range: { date_from: string } }[]
  expect(asked.find(({ uuid }) => uuid === EVENT(9))?.date_range.date_from).toBe('2026-12-22T08:29:00.000Z')
})

test('shows only exceptions with a recording', async () => {
  const { user, world } = renderApp(`${LIST}/${FIRST}`)
  await screen.findByRole('list', { name: 'Exceptions' })
  await user.click(screen.getByRole('button', { name: 'With recording' }))
  await waitFor(() => expect(sent(world, 'POST', `${API}/issues/${FIRST}/events`).at(-1)).toMatchObject({ with_recording: true }))
})

test('a click on a share filters, and can be undone', async () => {
  const { user, router } = renderApp(`${LIST}/${FIRST}`)
  await user.click(await screen.findByRole('tab', { name: 'Breakdown' }))
  await user.click(await screen.findByRole('button', { name: /^Browser Chrome, .*Filter by it$/ }))
  await waitFor(() =>
    expect(router.state.location.search).toMatchObject({
      filters: [{ type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }],
    }),
  )
  await user.click(await screen.findByRole('button', { name: 'Undo filter' }))
  await waitFor(() => expect((router.state.location.search as { filters?: unknown }).filters).toBeUndefined())
})

test('says what happened before the exception', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}?tab=timeline`)
  const card = await screen.findByRole('region', { name: 'Exception' })
  expect(await within(card).findByText('added to cart')).toBeTruthy()
  expect(within(card).getByText('https://shop.example.com/products')).toBeTruthy()
  await user.click(within(card).getByRole('button', { name: /^Custom events/ }))
  expect(within(card).queryByText('added to cart')).toBeNull()
})

test('offers a longer time and no filters when nothing is found', async () => {
  const { user, router } = renderApp(`${LIST}/${FIRST}?search=nothing-like-this`)
  expect(await screen.findByText('No exceptions found')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Show last 30 days' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ date_from: '-30d' }))
  await user.click(await screen.findByRole('button', { name: 'Remove filters' }))
  expect(await screen.findByRole('list', { name: 'Exceptions' })).toBeTruthy()
})

test('offers a rule after an issue was suppressed', async () => {
  const { user, world } = renderApp(`${LIST}/${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Status: Active' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Suppressed' }))
  const dialog = await screen.findByRole('dialog', { name: 'Suppress future exceptions?' })
  expect(await within(dialog).findByText(/40 exceptions in 2 issues/)).toBeTruthy()
  await user.click(within(dialog).getByRole('button', { name: 'Create rule' }))
  await waitFor(() => expect(sent(world, 'POST', `${API}/rules/suppression_rules`)).toHaveLength(1))
  expect(sent(world, 'POST', `${API}/rules/suppression_rules`)[0]).toMatchObject({
    filters: { values: [{ key: '$exception_types', value: ['TypeError'] }, { key: '$exception_values' }] },
    sampling_rate: 1,
  })
})

test('links a ticket in the panel, and removes it', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}#panel`)
  await user.click(await screen.findByRole('button', { name: 'Link a ticket' }))
  await user.type(await screen.findByRole('textbox', { name: 'Address' }), 'https://github.com/example/shop/issues/12')
  await user.click(screen.getByRole('button', { name: 'Link ticket' }))
  expect(await screen.findByRole('link', { name: 'example/shop#12' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Remove example/shop#12' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'example/shop#12' })).toBeNull())
})

test('says when an issue does not exist', async () => {
  renderApp(`${LIST}/0195eeee-0000-7000-8000-000000000099`)
  expect(await screen.findByText('There is no such issue')).toBeTruthy()
})

test('exceptions name the person, with one request for all rows', async () => {
  const { world } = renderApp(`${LIST}/${FIRST}`)
  const list = await screen.findByRole('list', { name: 'Exceptions' })
  expect(await within(list).findByText('visitor-3')).toBeTruthy()
  // Nobody is known by this id.
  expect(within(list).getByText('user-0')).toBeTruthy()
  const asked = sent(world, 'POST', '/api/projects/1/persons/batch_by_distinct_ids/')
  expect(asked).toHaveLength(1)
  expect((asked[0] as { distinct_ids: string[] }).distinct_ids).toContain('user-3')
})

// --- Insights ------------------------------------------------------------------------

test('shows numbers, trends and releases', async () => {
  renderApp(`${LIST}/insights`)
  const numbers = await screen.findByRole('region', { name: 'Key metrics' })
  expect(await within(numbers).findByText('Sessions with a crash')).toBeTruthy()
  const trends = screen.getByRole('region', { name: 'Trends' })
  const link = within(trends).getByRole('link', { name: 'Open Exception volume as insight' })
  expect(link.getAttribute('href')).toMatch(/^\/project\/1\/insights\/new\?/)
  // The tile, and the table in it.
  expect(screen.getAllByRole('region', { name: 'Exceptions by release' }).length).toBeGreaterThan(0)
})

test('chooses hours for a day and days for more', () => {
  expect(intervalOf({ date_from: '-24h', date_to: null })).toBe('hour')
  expect(intervalOf({ date_from: '-1d', date_to: null })).toBe('hour')
  expect(intervalOf({ date_from: '-30M', date_to: null })).toBe('hour')
  expect(intervalOf({ date_from: 'dStart', date_to: null })).toBe('hour')
  expect(intervalOf({ date_from: '-7d', date_to: null })).toBe('day')
  expect(intervalOf({ date_from: '-1m', date_to: null })).toBe('day')
  expect(intervalOf({ date_from: 'all', date_to: null })).toBe('day')
  expect(intervalOf({ date_from: '2026-12-01', date_to: '2026-12-01' })).toBe('hour')
  expect(intervalOf({ date_from: '2026-12-01', date_to: '2026-12-02' })).toBe('day')
})

// --- Configuration -------------------------------------------------------------------

test('addresses of before lead to the configuration', async () => {
  const { router } = renderApp(`${LIST}/rules?kind=suppression_rules`)
  expect(await screen.findByText('Drop 90%')).toBeTruthy()
  expect(router.state.location.pathname).toBe(`${LIST}/configuration`)
  expect(router.state.location.search).toMatchObject({ section: 'suppression_rules' })
})

test('tries a rule, and deletes it with a second click', async () => {
  const { user } = renderApp(`${LIST}/configuration?section=suppression_rules`)
  await user.click(await screen.findByRole('button', { name: /^Edit rule 1/ }))
  const dialog = await screen.findByRole('dialog', { name: 'Edit suppression rule' })
  expect(within(dialog).getByRole('textbox', { name: 'Share to drop, in percent' })).toHaveProperty('value', '90')
  await user.click(within(dialog).getByRole('button', { name: 'Test rule' }))
  expect(await within(dialog).findByText(/Fits 40 exceptions in 2 issues.*about 36 of 40/)).toBeTruthy()
  await user.click(within(dialog).getByRole('button', { name: 'Delete' }))
  await user.click(within(dialog).getByRole('button', { name: 'Click again to delete' }))
  await waitFor(() => expect(screen.queryByText('Drop 90%')).toBeNull())
  expect(screen.getByText('1 rule')).toBeTruthy()
})

test('changes the order of rules, and deletes several', async () => {
  const { user, world } = renderApp(`${LIST}/configuration?section=suppression_rules`)
  await user.click(await screen.findByRole('button', { name: 'Reorder' }))
  await user.click(screen.getByRole('button', { name: 'Move rule 1 down' }))
  // Nothing is saved before the end.
  expect(sent(world, 'PATCH', `${API}/rules/suppression_rules/reorder`)).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Finish reordering' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${API}/rules/suppression_rules/reorder`)).toEqual([{ orders: { r2: 0, r1: 1 } }]))
  await user.click(await screen.findByRole('button', { name: 'Select' }))
  await user.click(screen.getByRole('button', { name: 'Select all' }))
  await user.click(screen.getByRole('button', { name: 'Delete 2' }))
  await user.click(await screen.findByRole('button', { name: 'Delete rules' }))
  expect(await screen.findByText('No rules yet')).toBeTruthy()
})

test('a rule for a tag needs a tag', async () => {
  const { user, world } = renderApp(`${LIST}/configuration?section=tag_rules`)
  await user.click(await screen.findByRole('button', { name: 'Add rule' }))
  expect(await screen.findByRole('textbox', { name: 'Tag' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Save' })).toHaveProperty('disabled', true)
  expect(sent(world, 'POST', `${API}/rules/tag_rules`)).toEqual([])
})

test('changes when an issue is a spike, and lists the last ones', async () => {
  const { user } = renderApp(`${LIST}/configuration?section=spikes`)
  const threshold = await screen.findByRole('textbox', { name: 'Minimum' })
  expect(threshold).toHaveProperty('value', '500')
  const save = screen.getByRole('button', { name: 'Save' })
  await user.clear(threshold)
  expect(save).toHaveProperty('disabled', true)
  await user.type(threshold, '50')
  await user.click(save)
  expect(await screen.findByText('Saved')).toBeTruthy()
  expect(within(await screen.findByRole('table', { name: 'Recent spikes' })).getByText('640')).toBeTruthy()
})

test('shows symbol sets, why one is missing, and deletes the selected ones', async () => {
  const { user, world } = renderApp(`${LIST}/configuration?section=symbol_sets`)
  expect(await screen.findByText('This file has no source map.')).toBeTruthy()
  expect(screen.getByText('shop 1.4.0')).toBeTruthy()
  await user.click(screen.getByRole('checkbox', { name: 'Select all rows' }))
  await user.click(screen.getByRole('button', { name: 'Delete 2 selected' }))
  await user.click(await screen.findByRole('button', { name: 'Delete files' }))
  expect(await screen.findByText('No files yet')).toBeTruthy()
  expect(sent(world, 'POST', `${API}/symbol_sets/bulk_delete`)).toEqual([{ ids: ['s1', 's2'] }])
})

test('shows the commit of a release', async () => {
  renderApp(`${LIST}/configuration?section=releases`)
  const commit = await screen.findByRole('link', { name: '0123456' })
  expect(commit.getAttribute('href')).toBe('https://github.com/example/shop/commit/0123456789abcdef0123456789abcdef01234567')
})

// --- Pieces --------------------------------------------------------------------------

test('takes broken exceptions', () => {
  expect(readExceptions({})).toEqual([])
  expect(readExceptions({ $exception_list: [null, 1, {}] })).toEqual([{ type: 'Error', value: '' }])
  expect(stackText([{ type: 'A', value: 'b', stacktrace: { type: 'raw' } }])).toBe('A: b')
})

test('takes broken steps', () => {
  expect(readSteps({ uuid: 'a', properties: {} })).toEqual([])
  const steps = [null, 'x', { $message: 'no time' }, { $message: 'opened', $timestamp: '2026-12-22T13:00:00Z', $type: 'ui' }]
  expect(readSteps({ uuid: 'a', properties: { $exception_steps: steps } })).toMatchObject([{ kind: 'step', title: 'opened', detail: 'ui' }])
})

test('finds messages that differ only in ids and numbers', () => {
  const message = 'User 42 (0195eeee-0000-7000-8000-000000000001) has no cart.'
  const pattern = messagePattern(message)
  expect(pattern?.shown).toBe('User … (…) has no cart.')
  const regex = new RegExp(pattern?.regex ?? '')
  expect(regex.test(message)).toBe(true)
  expect(regex.test('User 7 (1195eeee-1111-7000-8000-000000000009) has no cart.')).toBe(true)
  expect(regex.test('User 7 (1195eeee-1111-7000-8000-000000000009) has no cart!')).toBe(false)
  expect(messagePattern('Loading failed')).toBeNull()
  expect(similarFilters({ name: 'E', description: 'Loading failed' }, 'similar')).toBeNull()
})

test('filters of which one is enough stay a group beside quick filters', () => {
  const [a, b, quick] = ['a', 'b', 'c'].map((key) => ({ type: 'event' as const, key, operator: 'is_set' as const }))
  expect(scopeOf({ filters: [a!, b!] }, [quick!]).filters).toEqual([a, b, quick])
  expect(scopeOf({ filters: [a!, b!], any: true }).filters).toEqual({ type: 'OR', values: [a, b] })
  expect(scopeOf({ filters: [a!, b!], any: true }, [quick!]).filters).toEqual({
    type: 'AND',
    values: [
      { type: 'OR', values: [a, b] },
      { type: 'AND', values: [quick] },
    ],
  })
})

test('names tickets and commits by their address', () => {
  expect(ticketName('https://linear.app/example/issue/SHOP-12/cart-is-empty')).toBe('SHOP-12')
  expect(ticketName('https://example.atlassian.net/browse/SHOP-7')).toBe('SHOP-7')
  expect(ticketName('https://tickets.example.com/t/99')).toBe('tickets.example.com/99')
  expect(commitUrl('https://user:secret@gitlab.com/a/b/c.git', '0123456')).toBe('https://gitlab.com/a/b/c/-/commit/0123456')
  expect(commitUrl('git@example.com:a/b.git', '0123456')).toBeUndefined()
  expect(commitUrl('https://github.com/a/b', 'main')).toBeUndefined()
})

test('only whole ids lead to a trace', () => {
  expect(traceIdOf('4BF92F3577B34DA6A3CE929D0E0E4736')).toBe('4bf92f3577b34da6a3ce929d0e0e4736')
  expect(['0'.repeat(32), 'abc', '', 7, undefined].map(traceIdOf)).toEqual([undefined, undefined, undefined, undefined, undefined])
})

test('exceptions are captured from here, without leaving the configuration', async () => {
  const { user, world } = renderApp(`${LIST}/configuration?section=general`)
  await user.click(await screen.findByRole('switch', { name: 'Enable exception autocapture' }))
  await waitFor(() => expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([{ settings: { autocapture_exceptions_opt_in: true } }]))
})
