import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { findRedirect } from '@/app/redirects'
import { renderApp } from '@/testing/render'

import type { TraceEvent } from './api'
import { diffLines } from './diff'
import { formatCost, formatSeconds } from './format'
import { quoted, toolTrend, trend } from './insights'
import { mcpAddress } from './mcp-page'
import { withoutPictures } from './message-view'
import { readMessages } from './messages'
import { MISSING } from './missing'
import { prompts } from './mock'
import { redirects } from './redirects'
import { describeInternal, hasText, threadText, toThread } from './thread'
import { ticksOf, toTimeline } from './timeline'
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

const call = (uuid: string) => ({ uuid, event: '$ai_generation', name: '', model: 'm', error: '', span_id: uuid }) as TraceEvent

test('a thread has every message once, although each call repeats those before it', () => {
  const texts = new Map([
    ['1', { $ai_input: [{ role: 'system', content: 'Be kind' }, { role: 'user', content: 'Hi' }], $ai_output_choices: [{ role: 'assistant', content: 'Hello' }] }],
    [
      '2',
      {
        $ai_input: [{ role: 'system', content: 'Be kind' }, { role: 'user', content: 'Hi' }, { role: 'assistant', content: 'Hello' }, { role: 'user', content: 'Hi' }],
        $ai_output_choices: [{ role: 'assistant', content: 'Hello again' }],
      },
    ],
  ])
  const turns = toThread([call('1'), call('2'), call('3')], texts)
  // The second "Hi" was said again, so it is there again.
  expect(turns.map(({ message, event: from }) => `${from.uuid} ${message.role}`)).toEqual(['1 system', '1 user', '1 assistant', '2 user', '2 assistant'])
  expect(turns.filter(({ isInternal }) => isInternal)).toHaveLength(1)
  expect(describeInternal(turns.slice(0, 1))).toBe('1 system prompt')
  expect(threadText(turns.slice(1, 3))).toBe('user: Hi\n\nassistant: Hello')
  expect(hasText(call('2'), texts.get('2'), 'hello AGAIN')).toBe(true)
  expect(hasText(call('1'), texts.get('1'), 'again')).toBe(false)
  expect(hasText(call('1'), undefined, ' ')).toBe(false)
})

test('a timeline starts each bar when the step began', () => {
  const at = (uuid: string, seconds: number, latency: number | null) =>
    ({ depth: 0, event: { ...event(uuid, uuid, ''), started_at: `2026-12-22T12:00:0${seconds}.000Z`, latency } })
  const { bars, length } = toTimeline([at('a', 0, 4), at('b', 1, 1), at('c', 2, null)])
  expect(length).toBe(4000)
  expect(bars.map(({ left, width }) => [left, width])).toEqual([[0, 1], [0.25, 0.25], [0.5, null]])
  expect(ticksOf(4000)).toEqual([0, 1000, 2000, 3000, 4000])
  expect(ticksOf(0)).toEqual([0])
  expect(toTimeline([]).bars).toEqual([])
})

test('compares two texts line by line', () => {
  const short = (before: string, after: string) => diffLines(before, after).map(({ kind, text }) => `${kind[0]} ${text}`)
  expect(short('a\nb\nc', 'a\nx\nc')).toEqual(['s a', 'r b', 'a x', 's c'])
  expect(short('a\nb\nc\nd', 'b\nq\nd')).toEqual(['r a', 's b', 'r c', 'a q', 's d'])
  expect(short('a', 'a\na')).toEqual(['s a', 'a a'])
})

test('no picture in a text calls a server', () => {
  expect(withoutPictures('See ![a cat](https://example.com/cat.png) and ![](https://example.com/b.png)')).toBe('See [a cat](https://example.com/cat.png) and [Picture](https://example.com/b.png)')
})

test('insights from the page keep its filters', () => {
  const place = { filters: { date_from: '-1h', date_to: null }, search: { model: 'm', user: 'u' }, withoutTests: true }
  expect(trend(place, [{ event: '$ai_generation', name: 'Calls' }])).toMatchObject({
    interval: 'hour',
    filterTestAccounts: true,
    dateRange: { date_from: '-1h' },
    properties: [{ key: '$ai_model', value: ['m'] }, { key: 'distinct_id', value: ['u'] }],
  })
  expect(quoted("it's \\")).toBe("'it\\'s \\\\'")
  expect(JSON.stringify(toolTrend(place, "a'b"))).toContain("a\\\\'b")
})

test('old addresses lead to the page that has their place', () => {
  const to = (path: string) => findRedirect(path, redirects)
  expect(to('ai-observability/traces/abc')).toBe('ai/traces/abc')
  expect(to('llm-observability/generations')).toBe('ai?view=generations')
  expect(to('llm-analytics/sessions/s1')).toBe('ai?view=sessions&session=s1')
  expect(to('prompt-management/prompts/tone')).toBe('ai/prompts/tone')
  expect(to('ai-evals/evaluations/1/runs')).toBe('missing/evaluations')
  expect(to('heatmaps')).toBe('missing/heatmaps')
  expect(to('notebooks/abc')).toBe('missing/notebooks')
  expect(to('maximum')).toBeUndefined()
  for (const [, target] of redirects) {
    const missing = /^missing\/(.+)$/.exec(target)?.[1]
    if (missing !== undefined) expect(Object.hasOwn(MISSING, missing), missing).toBe(true)
  }
})

test('names a product that is missing, and the way instead', async () => {
  renderApp('/project/1/missing/heatmaps')
  expect(await screen.findByText('Heatmaps is not part of this app.')).toBeTruthy()
  const pages = within(screen.getByRole('list', { name: 'Pages for it' }))
  expect(pages.getByRole('link', { name: 'Session replay' }).getAttribute('href')).toBe('/project/1/replay')
})

const drawer = (name: string) => screen.findByRole('dialog', { name })

test('from the dashboard to what was said', async () => {
  const { user } = renderApp('/project/1/ai')
  expect(await screen.findByText('$18.42')).toBeTruthy()
  expect(screen.getByText(/without a known price/)).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Traces' }))
  expect((await screen.findAllByText('Where is my order?')).length).toBeGreaterThan(0)
  await user.click(await screen.findByRole('link', { name: 'trace-1' }))
  const open = within(await drawer('Answer a question'))
  const steps = await open.findByRole('list', { name: 'Steps' })
  expect(within(steps).getAllByRole('listitem')).toHaveLength(5)
  expect(await open.findByText('Calls search_orders')).toBeTruthy()
  await user.click(within(steps).getByRole('button', { name: /search_orders/ }))
  expect(await open.findByText('Timeout: no answer from the shop')).toBeTruthy()
  // On to the next one of the list, and back out.
  await user.click(open.getByRole('button', { name: 'Next trace (N)' }))
  const next = within(await drawer('Summarise a review'))
  expect(next.getByText('2 of 2')).toBeTruthy()
  await user.click(next.getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('searches traces while somebody types, and comes back to the same list', async () => {
  const { user, router } = renderApp('/project/1/ai?view=traces')
  await user.type(await screen.findByLabelText('Search traces'), 'review')
  await waitFor(() => expect(router.state.location.search).toMatchObject({ search: 'review' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'trace-1' })).toBeNull())
  await user.click(await screen.findByRole('link', { name: 'trace-2' }))
  await user.click(within(await drawer('Summarise a review')).getByRole('link', { name: 'Open full page' }))
  await screen.findByRole('heading', { name: 'Summarise a review', level: 1 })
  await user.click(within(screen.getByRole('main')).getByRole('link', { name: 'AI observability' }))
  expect((await screen.findByLabelText<HTMLInputElement>('Search traces')).value).toBe('review')
  expect(router.state.location.search).toMatchObject({ view: 'traces', search: 'review' })
})

test('shows a trace as a conversation and over time, and finds words in it', async () => {
  const { user } = renderApp('/project/1/ai/traces/trace-1?show=thread')
  const talk = await screen.findByRole('list', { name: 'Conversation' })
  await waitFor(() => expect(within(talk).getAllByRole('listitem')).toHaveLength(2))
  await user.click(screen.getByRole('button', { name: /Show 2 internal messages/ }))
  expect(within(talk).getAllByRole('listitem')).toHaveLength(4)
  await user.click(screen.getByRole('tab', { name: 'Timeline' }))
  expect(within(await screen.findByRole('region', { name: 'Timeline' })).getByRole('button', { name: /^search_orders, Span, 200 ms, Error/ })).toBeTruthy()
  await user.type(screen.getByLabelText('Search in this trace'), 'arrives{Enter}')
  expect(await screen.findByText('1 step')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Next match' }))
  expect(await screen.findByText('1/1 steps')).toBeTruthy()
  expect((await screen.findByText('arrives')).tagName).toBe('MARK')
})

test('reads a session as one conversation', async () => {
  const { user, router } = renderApp('/project/1/ai?view=sessions')
  expect(await screen.findByText('Select a session to view it')).toBeTruthy()
  await user.click(within(await screen.findByRole('list', { name: 'Sessions' })).getByRole('button', { name: /Answer a question/ }))
  const turns = await screen.findByRole('list', { name: 'Turns' })
  expect(await within(turns).findByText('It arrives tomorrow.')).toBeTruthy()
  expect(within(turns).getAllByRole('link', { name: 'Open full trace' })).toHaveLength(2)
  expect(router.state.location.search).toMatchObject({ session: 'chat-1' })
})

test('from an error and a tool to where they were', async () => {
  const { user, world } = renderApp('/project/1/ai?view=errors')
  await user.click(await screen.findByRole('button', { name: 'Rate limit of <N> requests reached' }))
  expect(await screen.findByRole('link', { name: 'trace-2' })).toBeTruthy()
  await waitFor(() => expect(screen.queryByRole('link', { name: 'trace-1' })).toBeNull())
  expect(screen.getByRole('button', { name: 'Remove the filter for the error' })).toBeTruthy()
  expect(world.requests.some(({ path, query }) => path.endsWith('/ai/traces/') && query.includes('error=Rate'))).toBe(true)

  await user.click(screen.getByRole('button', { name: 'Remove the filter for the error' }))
  await user.click(screen.getByRole('tab', { name: 'Tools' }))
  const row = (await screen.findByRole('button', { name: 'search_orders' })).closest('tr')!
  expect(within(row).getByText('110')).toBeTruthy()
  expect(within(row).getByTitle('11 of 110 runs')).toBeTruthy()
  await user.click(within(row).getByRole('button', { name: 'search_orders' }))
  await waitFor(() => expect(world.requests.some(({ path, query }) => path.endsWith('/ai/events/') && query.includes('tool=search_orders'))).toBe(true))
})

test('the server sorts, the largest first', async () => {
  const { user, world } = renderApp('/project/1/ai?view=users')
  const last = () => world.requests.filter(({ path }) => path.endsWith('/ai/users/')).at(-1)?.query ?? ''
  await user.click(await screen.findByRole('button', { name: 'Errors' }))
  await waitFor(() => expect(last()).toContain('sort=errors'))
  expect(last()).not.toContain('ascending')
  await user.click(screen.getByRole('button', { name: 'Errors' }))
  await waitFor(() => expect(last()).toContain('ascending=true'))
})

test('says so when a trace is not there', async () => {
  renderApp('/project/1/ai/traces/none')
  expect(await screen.findByText('Not found.')).toBeTruthy()
})

test('publishes a prompt after a look at what has changed, and moves a label', async () => {
  const { user, world } = renderApp('/project/1/ai/prompts/support-agent')
  expect((await screen.findByRole('region', { name: 'Prompt' })).textContent).toBe('Help {{name}}. Be brief.')
  await user.click(screen.getByRole('button', { name: 'New version' }))
  await user.type(screen.getByLabelText('Prompt'), ' Thanks.')
  await user.click(screen.getByRole('button', { name: 'Publish version 3' }))
  const review = within(await screen.findByRole('dialog', { name: 'Review changes' }))
  expect(review.getByRole('region', { name: 'Changes of the prompt' }).textContent).toContain('Added: Help {{name}}. Be brief. Thanks.')
  await user.type(review.getByLabelText('What changed?'), 'Kinder')
  await user.click(review.getByRole('button', { name: 'Publish' }))
  expect(await screen.findByRole('heading', { name: 'Version 3' })).toBeTruthy()
  expect(prompts(world).versions[0]).toMatchObject({ prompt: 'Help {{name}}. Be brief. Thanks.', version_description: 'Kinder' })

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
  await user.click(await screen.findByRole('button', { name: 'New version' }))
  await user.type(screen.getByLabelText('Prompt'), '!')
  const [last] = prompts(world).versions
  if (last) prompts(world).versions = [{ ...last, version: 9 }]
  await user.click(screen.getByRole('button', { name: 'Publish version 3' }))
  await user.click(await screen.findByRole('button', { name: 'Publish' }))
  expect(await screen.findByText(/newer version/)).toBeTruthy()
})

test('brings an old version of a prompt back', async () => {
  const { user, world } = renderApp('/project/1/ai/prompts/support-agent')
  await user.click(await screen.findByRole('button', { name: 'Compare versions' }))
  expect((await screen.findByRole('region', { name: 'Changes from version 1 to 2' })).textContent).toContain('Removed: Help {{name}}.')
  await user.click(within(screen.getByRole('list', { name: 'Versions' })).getByRole('link', { name: /^Version 1/ }))
  await user.click(await screen.findByRole('button', { name: 'New version from v1' }))
  expect(screen.getByLabelText<HTMLTextAreaElement>('Prompt').value).toBe('Help {{name}}.')
  await user.click(screen.getByRole('button', { name: 'Publish version 3' }))
  await user.click(await screen.findByRole('button', { name: 'Publish' }))
  await waitFor(() => expect(prompts(world).versions[0]).toMatchObject({ version: 3, prompt: 'Help {{name}}.' }))
})

test('archives a prompt in the list, takes it back, and duplicates it', async () => {
  const { user, world } = renderApp('/project/1/ai/prompts')
  expect(await screen.findByText('production: v1')).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Archive' }))
  expect(await screen.findByText('No prompts yet')).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('link', { name: 'support-agent' })).toBeTruthy()
  // The server drops labels, the way back sets them again.
  await waitFor(() => expect(prompts(world).versions.find(({ version }) => version === 1)?.labels).toEqual(['production']))

  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Duplicate' }))
  await user.click(await screen.findByRole('button', { name: 'Duplicate' }))
  expect(await screen.findByRole('heading', { name: 'support-agent-copy' })).toBeTruthy()
})

test('finds prompts, also archived ones', async () => {
  const { user } = renderApp('/project/1/ai/prompts')
  await user.type(await screen.findByLabelText('Search prompts'), 'nothing')
  expect(await screen.findByText('No prompts match these filters')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Clear filters' }))
  expect(await screen.findByRole('link', { name: 'support-agent' })).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Show archived' }))
  expect(await screen.findByText('Nothing is archived')).toBeTruthy()
})

test('says which prompts contain a prompt', async () => {
  renderApp('/project/1/ai/prompts/support-agent')
  const list = await screen.findByRole('list', { name: 'Contained in' })
  expect(list.textContent).toBe('triage label production')
  expect(within(list).getByRole('link', { name: 'triage' }).getAttribute('href')).toBe('/project/1/ai/prompts/triage')
})

test('creates a prompt', async () => {
  const { user } = renderApp('/project/1/ai/prompts')
  await user.click(await screen.findByRole('link', { name: 'New prompt' }))
  await user.type(await screen.findByLabelText('Name'), 'a b')
  await user.type(screen.getByLabelText('Prompt'), 'Hello')
  await user.click(screen.getByRole('button', { name: 'Create prompt' }))
  expect(await screen.findByText(/only letters, digits/)).toBeTruthy()
  await user.clear(screen.getByLabelText('Name'))
  await user.type(screen.getByLabelText('Name'), 'greeting')
  await user.click(screen.getByRole('button', { name: 'Create prompt' }))
  expect(await screen.findByRole('heading', { name: 'greeting' })).toBeTruthy()
})

test('tells how to connect an assistant', async () => {
  const { user } = renderApp('/project/1/ai/mcp')
  expect((await screen.findAllByText(/\/mcp$/)).length).toBeGreaterThan(0)
  await user.click(screen.getByRole('switch', { name: 'Start with this project' }))
  await user.click(screen.getByRole('switch', { name: 'Read only' }))
  await user.click(screen.getByRole('tab', { name: 'Codex' }))
  const { origin } = window.location
  expect((await screen.findByRole('region', { name: 'Command for Codex' })).textContent).toBe(
    `codex mcp add analytics --url "${origin}/mcp?project_id=1&readonly=true"`,
  )
  expect(screen.getByRole('link', { name: 'Connected apps' }).getAttribute('href')).toBe('/project/1/settings/connected-apps')
  // The key is the second way, with the same address.
  expect(screen.getByRole('region', { name: 'Configuration file' }).textContent).toContain('project_id=1&readonly=true')
  expect(mcpAddress('https://a.example', { project: null, readOnly: false, allTools: true })).toBe('https://a.example/mcp?tools=all')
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

test('says which tool came after which, of all and around one', async () => {
  const { user, world } = renderApp('/project/1/ai?view=tools')
  await user.click(await screen.findByRole('button', { name: 'Order of tools' }))
  const all = within(await screen.findByRole('dialog', { name: 'Order of tools' }))
  expect(await all.findByText('read_page')).toBeTruthy()
  await user.click(all.getByRole('button', { name: 'Traces' }))
  const last = () => world.requests.filter(({ path }) => path.endsWith('/ai/tools/order/')).at(-1)?.query ?? ''
  await waitFor(() => expect(last()).toContain('sort=traces'))
  await user.keyboard('{Escape}')
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())

  const row = (await screen.findByRole('button', { name: 'send_mail' })).closest('tr') as HTMLElement
  await user.click(within(row).getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Show what comes before and after' }))
  const one = within(await screen.findByRole('dialog', { name: 'Before and after send_mail' }))
  expect(await one.findByText('search_orders')).toBeTruthy()
  expect(one.getByText('End of the trace')).toBeTruthy()
  expect(one.queryByText('read_page')).toBeNull()
  expect(last()).toContain('tool=send_mail')
})
