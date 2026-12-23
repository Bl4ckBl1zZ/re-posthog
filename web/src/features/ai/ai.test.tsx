import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import type { TraceEvent } from './api'
import { formatCost, formatSeconds } from './format'
import { readMessages } from './messages'
import { prompts } from './mock'
import { toTree } from './tree'

const event = (uuid: string, span_id: string, parent_id: string) => ({ uuid, span_id, parent_id, event: '$ai_span' }) as TraceEvent

test('puts every step below its parent', () => {
  const rows = toTree([event('1', 'a', 'root'), event('2', 'b', 'a'), event('3', 'c', 'root'), event('4', 'd', 'b')])
  expect(rows.map((row) => [row.event.uuid, row.depth])).toEqual([['1', 0], ['2', 1], ['4', 2], ['3', 0]])
  // Wrong ids: a circle, itself, and none.
  const odd = toTree([event('1', 'a', 'b'), event('2', 'b', 'a'), event('3', 'c', 'c'), event('4', '', '')])
  expect(odd.map((row) => row.event.uuid).toSorted()).toEqual(['1', '2', '3', '4'])
})

test('reads messages of all providers', () => {
  const only = (value: unknown) => readMessages(value, 'user')[0]
  expect(only('Hi')).toEqual({ role: 'user', parts: [{ kind: 'text', text: 'Hi' }] })
  expect(only('[{"role":"system","content":"Hi"}]')).toEqual({ role: 'system', parts: [{ kind: 'text', text: 'Hi' }] })
  expect(only({ choices: [{ message: { role: 'assistant', content: null, tool_calls: [{ function: { name: 'f', arguments: '{"a":1}' } }] } }] })).toEqual({
    role: 'assistant',
    parts: [{ kind: 'call', name: 'f', data: { a: 1 } }],
  })
  expect(only([{ role: 'model', parts: [{ text: 'Hi' }, { functionCall: { name: 'f', args: {} } }] }])?.parts).toHaveLength(2)
  expect(only([{ role: 'assistant', parts: [{ type: 'text', content: 'Hi' }] }])?.parts).toEqual([{ kind: 'text', text: 'Hi' }])
  expect(only([{ role: 'tool', content: '{"ok":true}' }])?.parts).toEqual([{ kind: 'result', name: '', data: { ok: true } }])
  // Pictures from other servers are not loaded.
  expect(only([{ content: [{ type: 'image_url', image_url: { url: 'https://example.com/a.png' } }] }])?.parts[0]?.kind).toBe('other')
  expect(readMessages(undefined, 'user')).toEqual([])
  expect(() => readMessages([null, 5, { content: [null] }], 'user')).not.toThrow()
})

test('small amounts keep their digits', () => {
  expect([0, 0.00045, 0.0123, 1.5, 1234.567, null].map(formatCost)).toEqual(['$0', '$0.00045', '$0.012', '$1.5', '$1,234.57', '–'])
  expect([0.25, 3.44, 75].map(formatSeconds)).toEqual(['250 ms', '3.4 s', '1 min 15 s'])
})

test('from the overview to what was said', async () => {
  const { user } = renderApp('/project/1/ai')
  expect(await screen.findByText('$18.42')).toBeTruthy()
  expect(screen.getByText(/without a known price/)).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Traces' }))
  await user.click(await screen.findByRole('link', { name: /Answer a question/ }))
  const steps = await screen.findByRole('list', { name: 'Steps' })
  expect(within(steps).getAllByRole('listitem')).toHaveLength(5)
  expect(await screen.findByText('Where is my order?')).toBeTruthy()
  expect(screen.getByText('Calls search_orders')).toBeTruthy()
  await user.click(within(steps).getByRole('link', { name: /search_orders/ }))
  expect(await screen.findByText('Timeout: no answer from the shop')).toBeTruthy()
})

test('finds traces by session, user and error', async () => {
  const { user } = renderApp('/project/1/ai?view=sessions')
  await user.click(await screen.findByRole('button', { name: 'chat-1' }))
  expect(await screen.findByRole('link', { name: /Answer a question/ })).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Only with errors' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: /Answer a question/ })).toBeNull())
  expect(screen.getByRole('link', { name: /Summarise a review/ })).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Errors' }))
  expect(await screen.findByText('Rate limit of <N> requests reached')).toBeTruthy()
})

test('says so when a trace is not there', async () => {
  renderApp('/project/1/ai/traces/none')
  expect(await screen.findByText('Not found.')).toBeTruthy()
})

test('publishes a prompt and moves a label', async () => {
  const { user, world } = renderApp('/project/1/ai/prompts/support-agent')
  const text = await screen.findByLabelText('Prompt')
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Publish version 3' }).disabled).toBe(true)
  await user.type(text, ' Thanks.')
  await user.click(screen.getByRole('button', { name: 'Publish version 3' }))
  expect(await screen.findByRole('heading', { name: 'Version 3' })).toBeTruthy()
  expect(prompts(world).versions[0]?.prompt).toBe('Help {{name}}. Be brief. Thanks.')

  const label = screen.getByLabelText('Put a label on version 3')
  await user.type(label, 'latest')
  await user.click(screen.getByRole('button', { name: 'Set label' }))
  expect(await screen.findByText(/always the newest version/)).toBeTruthy()
  await user.clear(label)
  await user.type(label, 'production')
  await user.click(screen.getByRole('button', { name: 'Set label' }))
  const labels = screen.getByRole('list', { name: 'Labels' })
  await waitFor(() => expect(labels.textContent).toContain('production on version 3'))
})

test('a colleague was faster', async () => {
  const { user, world } = renderApp('/project/1/ai/prompts/support-agent')
  await user.type(await screen.findByLabelText('Prompt'), '!')
  const [last] = prompts(world).versions
  if (last) prompts(world).versions = [{ ...last, version: 9 }]
  await user.click(screen.getByRole('button', { name: 'Publish version 3' }))
  expect(await screen.findByText(/newer version/)).toBeTruthy()
})

test('says which prompts contain a prompt', async () => {
  renderApp('/project/1/ai/prompts/support-agent')
  const list = await screen.findByRole('list', { name: 'Contained in' })
  expect(list.textContent).toBe('triage label production')
  expect(within(list).getByRole('link', { name: 'triage' }).getAttribute('href')).toBe('/project/1/ai/prompts/triage')
})

test('creates a prompt', async () => {
  const { user } = renderApp('/project/1/ai/prompts')
  await user.click(await screen.findByRole('button', { name: 'New prompt' }))
  await user.type(screen.getByLabelText('Name'), 'a b')
  await user.type(screen.getByLabelText('Prompt'), 'Hello')
  await user.click(screen.getByRole('button', { name: 'Create prompt' }))
  expect(await screen.findByText(/only letters, digits/)).toBeTruthy()
  await user.clear(screen.getByLabelText('Name'))
  await user.type(screen.getByLabelText('Name'), 'greeting')
  await user.click(screen.getByRole('button', { name: 'Create prompt' }))
  expect(await screen.findByRole('heading', { name: 'greeting' })).toBeTruthy()
})

test('tells how to connect an assistant', async () => {
  renderApp('/project/1/ai/mcp')
  expect((await screen.findAllByText(/\/mcp$/)).length).toBeGreaterThan(0)
})

test('leaves out test users if the project says so, until somebody wants to see them', async () => {
  const { user, world } = renderApp('/project/1/ai', (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  const asked = () => world.requests.filter(({ path }) => path.endsWith('/ai/overview/')).at(-1)?.query
  const leaveOut = await screen.findByRole('switch', { name: 'Leave out internal and test users' })
  await waitFor(() => expect(asked()).toContain('filter_test_accounts=true'))
  expect(leaveOut.getAttribute('aria-checked')).toBe('true')
  await user.click(leaveOut)
  await waitFor(() => expect(asked()).not.toContain('filter_test_accounts'))
})
