import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { readExceptions, stackText } from './stack'

const LIST = '/project/1/error_tracking'
const API = '/api/projects/1/error_tracking'
const FIRST = '0195eeee-0000-7000-8000-000000000001'

test('lists issues and resolves the selected ones', async () => {
  const { user, world } = renderApp(LIST)
  await user.click(await screen.findByRole('checkbox', { name: 'Select TypeError' }))
  expect(screen.getByRole('group', { name: 'Selected issues' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Resolve' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'TypeError' })).toBeNull())
  expect(sent(world, 'POST', `${API}/issues/bulk`)).toEqual([{ action: 'set_status', ids: [FIRST], status: 'resolved' }])
  expect(screen.getByRole('link', { name: 'TimeoutError' })).toBeTruthy()
})

test('merges into the oldest issue', async () => {
  const { user, world } = renderApp(LIST)
  await user.click(await screen.findByRole('checkbox', { name: 'Select TimeoutError' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select TypeError' }))
  await user.click(screen.getByRole('button', { name: 'Merge' }))
  await user.click(await screen.findByRole('button', { name: 'Merge issues' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'TimeoutError' })).toBeNull())
  expect(sent(world, 'POST', `${API}/issues/${FIRST}/merge`)).toEqual([
    { ids: ['0195eeee-0000-7000-8000-000000000002'] },
  ])
})

test('the address holds what the list shows', async () => {
  const { user, world, router } = renderApp(`${LIST}?status=all&assignee=2`)
  await screen.findByRole('link', { name: 'TimeoutError' })
  expect(screen.queryByRole('link', { name: 'TypeError' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Users' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ order: 'users', status: 'all' }))
  await waitFor(() =>
    expect(sent(world, 'POST', `${API}/issues/query`).at(-1)).toMatchObject({ order_by: 'users', status: null, assignee: 2 }),
  )
})

test('shows the stack with the place of the error first, its code and the recording', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}`)
  const stack = await screen.findByRole('region', { name: 'TypeError' })
  expect(within(stack).getAllByRole('listitem').map((item) => item.textContent)[0]).toContain('total')
  expect(within(stack).queryByText('renderWithHooks')).toBeNull()
  expect((await screen.findByRole('region', { name: 'Code around line 42' })).textContent).toContain('item.price')
  await user.click(screen.getByRole('switch', { name: 'Show frames of libraries' }))
  expect(within(stack).getByText('renderWithHooks')).toBeTruthy()
  expect(screen.getAllByRole('link', { name: 'Watch' })[0]?.getAttribute('href')).toMatch(
    /^\/project\/1\/replay\/session-0\?at=2026-12-22/,
  )
})

test('changes the status of an issue', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Resolve' }))
  expect(await screen.findByRole('button', { name: 'Status: Resolved' })).toBeTruthy()
})

test('says how bad an issue is, and finds it by that', async () => {
  const { user } = renderApp(`${LIST}/${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Severity: High' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Critical' }))
  expect(await screen.findByRole('button', { name: 'Severity: Critical' })).toBeTruthy()
  renderApp(`${LIST}?severity=high`)
  expect(await screen.findByRole('link', { name: 'TypeError' })).toBeTruthy()
  expect(screen.queryByRole('link', { name: 'TimeoutError' })).toBeNull()
})

test('adds and removes tags, and finds issues by them', async () => {
  const { user, world } = renderApp(`${LIST}/${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Add tag' }))
  await user.click(await screen.findByRole('button', { name: 'payment' }))
  await user.click(await screen.findByRole('button', { name: 'Remove tag cart' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Remove tag cart' })).toBeNull())
  expect(screen.getByRole('button', { name: 'Remove tag payment' })).toBeTruthy()
  expect(sent(world, 'POST', `${API}/issues/bulk`)).toEqual([
    { action: 'add_tag', ids: [FIRST], tag: 'payment' },
    { action: 'remove_tag', ids: [FIRST], tag: 'cart' },
  ])
  renderApp(`${LIST}?tag=cart`)
  expect(await screen.findByRole('link', { name: 'TypeError' })).toBeTruthy()
  expect(screen.queryByRole('link', { name: 'TimeoutError' })).toBeNull()
})

test('makes a rule for a tag', async () => {
  const { user, world } = renderApp(`${LIST}/rules?kind=tag_rules`)
  await user.click(await screen.findByRole('button', { name: 'Add rule' }))
  expect(await screen.findByRole('textbox', { name: 'Tag' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Save rule' })).toHaveProperty('disabled', true)
  expect(sent(world, 'POST', `${API}/rules/tag_rules`)).toEqual([])
})

test('says when an issue does not exist', async () => {
  renderApp(`${LIST}/0195eeee-0000-7000-8000-000000000099`)
  expect(await screen.findByText('There is no such issue')).toBeTruthy()
})

test('shows and deletes rules', async () => {
  const { user } = renderApp(`${LIST}/rules?kind=suppression_rules`)
  expect(await screen.findByText(/Drop 90% of them/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Edit rule' }))
  expect(await screen.findByRole('textbox', { name: 'Share to drop, in percent' })).toHaveProperty('value', '90')
  await user.click(screen.getByRole('button', { name: 'Cancel' }))
  await user.click(await screen.findByRole('button', { name: 'Delete rule' }))
  await user.click(await screen.findByRole('button', { name: 'Delete rule' }))
  expect(await screen.findByText('No rules yet')).toBeTruthy()
})

test('changes when an issue is a spike', async () => {
  const { user } = renderApp(`${LIST}/rules?kind=spikes`)
  const threshold = await screen.findByRole('textbox', { name: 'At least this many in five minutes' })
  expect(threshold).toHaveProperty('value', '500')
  const save = screen.getByRole('button', { name: 'Save' })
  await user.clear(threshold)
  expect(save).toHaveProperty('disabled', true)
  await user.type(threshold, '50')
  await user.click(save)
  expect(await screen.findByText('Saved')).toBeTruthy()
})

test('shows source maps and why one is missing', async () => {
  renderApp(`${LIST}/source-maps`)
  expect(await screen.findByText('This file has no source map.')).toBeTruthy()
  expect(screen.getByText('shop 1.4.0')).toBeTruthy()
})

test('shows errors of the server', async () => {
  renderApp(LIST, (world) => {
    world.intercept = ({ path }) =>
      path.endsWith('/issues/query') ? fail(400, 'invalid_input', 'That range is too long.') : undefined
  })
  expect(await screen.findByText('That range is too long.')).toBeTruthy()
})

test('takes broken exceptions', () => {
  expect(readExceptions({})).toEqual([])
  expect(readExceptions({ $exception_list: [null, 1, {}] })).toEqual([{ type: 'Error', value: '' }])
  expect(stackText([{ type: 'A', value: 'b', stacktrace: { type: 'raw' } }])).toBe('A: b')
})

test('exceptions name the person, with one request for all rows', async () => {
  const { world } = renderApp(`${LIST}/${FIRST}`)
  const table = await screen.findByRole('table', { name: 'Exceptions' })
  expect(await within(table).findByText('visitor-3')).toBeTruthy()
  // Nobody is known by this id.
  expect(within(table).getByText('user-0')).toBeTruthy()
  const asked = sent(world, 'POST', '/api/projects/1/persons/batch_by_distinct_ids/')
  expect(asked).toHaveLength(1)
  expect((asked[0] as { distinct_ids: string[] }).distinct_ids).toContain('user-3')
})
