import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import type { World } from '@/testing/world'

import { findRedirect } from '@/app/redirects'

import { formatBytes } from './bytes'
import { spanOf, unitOf } from './deliveries'
import { findMistakes, toInputs, toTexts } from './inputs'
import { describeEvents, draftsOf, findMappingMistakes, toMappings } from './mappings'
import { linesOf, withGaps } from './metrics'
import { destinations } from './mock'
import { redirects } from './redirects'
import { readEvent } from './test-panel'
import { volumeQuery } from './volume'

/** Renders and gives the state of the fake server. */
function open(path: string) {
  let world: World | undefined
  const app = renderApp(path, (created) => {
    world = created
  })
  return { ...app, state: () => destinations(world as World) }
}

test('lists what there is and why one is off', async () => {
  const { user } = open('/project/1/destinations')
  const row = (await screen.findByText('Orders to the shop')).closest('tr') as HTMLElement
  expect(within(row).getByText('Switched off')).toBeTruthy()
  expect(within(row).getByRole('link', { name: /41 failed/ }).getAttribute('href')).toContain('tab=metrics')
  await user.click(screen.getByRole('checkbox', { name: 'Show paused' }))
  await waitFor(() => expect(screen.queryByText('Orders to the shop')).toBeNull())
  await user.type(screen.getByRole('searchbox', { name: 'Search' }), 'nothing')
  expect(await screen.findByText('Nothing matches these filters')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Clear filters' }))
  expect(await screen.findByText('Orders to the shop')).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Batch exports' }))
  expect(await screen.findByText('Data lake')).toBeTruthy()
})

test('pauses and deletes in the list, and takes it back', async () => {
  const { user, state } = open('/project/1/destinations')
  const menu = async () => {
    const row = (await screen.findByText('New customers')).closest('tr') as HTMLElement
    await user.click(within(row).getByRole('button', { name: 'More' }))
  }
  await menu()
  await user.click(await screen.findByRole('menuitem', { name: 'Pause' }))
  await waitFor(() => expect(state().items[0]?.enabled).toBe(false))
  await menu()
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await waitFor(() => expect(state().items).toHaveLength(1))
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await waitFor(() => expect(state().items).toHaveLength(2))
  expect(await screen.findByText('New customers')).toBeTruthy()
})

test('starts with the action and the event of the address', async () => {
  const { user, state } = open('/project/1/destinations/new?action=31&event=order%20completed')
  await user.click(await screen.findByRole('link', { name: /Webhook/ }))
  const list = await screen.findByRole('list', { name: 'Events that are sent' })
  expect(within(list).getAllByRole('listitem')).toHaveLength(2)
  expect(within(list).getByText('order completed')).toBeTruthy()
  await user.type(screen.getByRole('textbox', { name: 'Address' }), 'https://a.example/x')
  await user.click(screen.getByRole('switch', { name: 'Enable destination' }))
  await user.click(screen.getByRole('button', { name: 'Create destination' }))
  await waitFor(() => expect(state().items).toHaveLength(3))
  const made = state().items.at(-1)
  expect(made?.filters.events?.map(({ id }) => id)).toEqual(['order completed'])
  expect(made?.filters.actions?.map(({ id }) => id)).toEqual([31])
  expect(made?.enabled).toBe(false)
})

test('makes a webhook, after a mistake', async () => {
  const { user, state } = open('/project/1/destinations/new')
  await user.click(await screen.findByRole('link', { name: /Webhook/ }))
  const address = await screen.findByRole('textbox', { name: 'Address' })
  await user.type(address, 'shop')
  await user.click(screen.getByRole('button', { name: 'Create destination' }))
  expect(await screen.findByText(/must start with https/)).toBeTruthy()
  await user.clear(address)
  await user.type(address, 'https://a.example/x')
  await user.type(screen.getByRole('textbox', { name: /^Secret headers/ }), 'Authorization: Bearer 1:2')
  await user.click(screen.getByRole('button', { name: 'Create destination' }))
  expect(await screen.findByRole('heading', { name: 'Webhook', level: 1 })).toBeTruthy()
  const made = state().items.at(-1)
  expect(made?.inputs['url']).toBe('https://a.example/x')
  expect(made?.inputs['secret_headers']).toEqual({ secret: true })
  expect(made?.inputs['body']).toEqual({ event: '{event}', person: '{person}' })
})

test('sends new errors, with a text for them', async () => {
  const { user, state } = open('/project/1/destinations/new?template=slack')
  const text = await screen.findByRole<HTMLTextAreaElement>('textbox', { name: 'Message' })
  const box = screen.getByRole('checkbox', { name: 'New error' })
  await user.click(box)
  expect(text.value).toBe('New error: {event.properties.name}')
  await user.click(box)
  expect(text.value).toBe('*{person.name}* did _{event.event}_')
  await user.type(text, '!')
  await user.click(box)
  expect(text.value).toBe('*{person.name}* did _{event.event}_!')
  await user.type(screen.getByLabelText('Webhook address'), 'https://a.example/x')
  await user.click(screen.getByRole('button', { name: 'Create destination' }))
  await screen.findByRole('heading', { name: 'Slack', level: 1 })
  expect(state().items.at(-1)?.filters.events).toEqual([
    { id: '$error_tracking_issue_created', name: '$error_tracking_issue_created', type: 'events' },
  ])
})

test('sends a test and saves a change without touching the secret', async () => {
  const { user, state, world } = open('/project/1/destinations/a1')
  const text = await screen.findByRole('textbox', { name: 'Message' })
  await user.clear(text)
  await user.type(text, 'Hello')
  await user.click(screen.getByRole('button', { name: 'Start testing' }))
  const event = await screen.findByLabelText<HTMLTextAreaElement>('Event to test with')
  expect(event.value).toContain('"signed_up"')
  await user.click(screen.getByRole('switch', { name: 'Make real HTTP requests' }))
  await user.click(screen.getByRole('button', { name: 'Send a test' }))
  expect(await screen.findByText('“signed_up” fits, and this would be sent.')).toBeTruthy()
  expect(screen.getByRole('region', { name: 'Request' }).textContent).toContain('POST https://shop.example.com')
  expect(world.requests.findLast(({ path }) => path.endsWith('/destinations/test'))?.body).toMatchObject({ pretend: true, id: 'a1', event: { event: 'signed_up' } })
  await user.click(screen.getByRole('button', { name: 'Clear test result' }))
  await user.click(screen.getByRole('button', { name: 'Load another event' }))
  await waitFor(() => expect(screen.getByLabelText<HTMLTextAreaElement>('Event to test with').value).toContain('"number": 1'))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(state().items[0]?.inputs).toEqual({ url: { secret: true }, text: 'Hello' }))
})

test('sends once per person if somebody wants that', async () => {
  const { user, state } = open('/project/1/destinations/a1')
  await user.click(await screen.findByRole('combobox', { name: 'Trigger options' }))
  await user.click(await screen.findByRole('option', { name: 'Run once per person per interval' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(state().items[0]?.masking).toEqual({ by: 'person', seconds: 1800 }))
})

test('shows deliveries and sends failed ones again', async () => {
  const { user, state } = open('/project/1/destinations/a1?tab=deliveries&status=failed')
  expect(await screen.findByText('The other side refused it: status 404.')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Re-run…' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Re-run invocations' }))
  expect(await dialog.findByText('1 event will be sent again.')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Re-run 1' }))
  expect(await screen.findByText('1 event will be sent again')).toBeTruthy()
  expect(state().deliveries.filter(({ status }) => status === 'pending')).toHaveLength(1)
})

test('sends the chosen deliveries again', async () => {
  const { user, state } = open('/project/1/destinations/a1?tab=deliveries')
  await user.click((await screen.findAllByRole('checkbox', { name: 'Select this row' }))[0] as HTMLElement)
  await user.click(screen.getByRole('button', { name: 'Re-run 1' }))
  await waitFor(() => expect(state().deliveries.map(({ status }) => status)).toEqual(['pending', 'failed', 'sent']))
})

test('shows what was sent over time', async () => {
  open('/project/1/destinations/a1?tab=metrics')
  expect((await screen.findAllByText('222')).length).toBeGreaterThan(0)
  // The day between them has a 0, or the bars would stand side by side.
  expect(withGaps([{ at: '2026-12-19T23:00:00Z' }, { at: '2026-12-21T23:00:00Z' }], 'day', 'Europe/Berlin').map(({ day, point }) => [day, point !== undefined])).toEqual([
    ['2026-12-20', true],
    ['2026-12-21', false],
    ['2026-12-22', true],
  ])
  expect(withGaps([{ at: '2026-12-21T23:00:00Z' }], 'hour', 'UTC')[0]?.day).toBe('2026-12-21 23:00:00')
  expect(withGaps([], 'day', 'UTC')).toEqual([])
})

test('counts invocations over time in hours or days, by the time that is chosen', () => {
  const unit = (date_from: string | null, date_to: string | null = null) => unitOf({ date_from, date_to })
  expect([unit('-24h'), unit('-2d'), unit('dStart'), unit('2026-12-22', '2026-12-22'), unit('2026-12-22T14:00:00', '2026-12-22T14:59:59')]).toEqual(Array(5).fill('hour'))
  expect([unit('-7d'), unit('all'), unit('2026-12-20', '2026-12-22')]).toEqual(['day', 'day', 'day'])
  const lines = linesOf([{ at: '2026-12-22T14:00:00Z', sent: 3, failed: 1, skipped: 0, pending: 0 }], 'hour', 'UTC')
  expect(lines.map(({ label, count }) => [label, count])).toEqual([['Success', 3], ['Failure', 1], ['Skipped', 0], ['Waiting', 0]])
  expect(lines[0]?.days).toEqual(['2026-12-22 14:00:00'])
})

test('switches one on again, duplicates and deletes it', async () => {
  const { user, state } = open('/project/1/destinations/b2')
  expect(await screen.findByText(/The last 50 attempts failed/)).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Enable destination' }))
  await waitFor(() => expect(state().items[1]?.enabled).toBe(true))
  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Duplicate' }))
  expect(await screen.findByText('Orders to the shop (copy)')).toBeTruthy()
  expect(state().items.at(-1)?.enabled).toBe(false)
  await user.click(screen.getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await waitFor(() => expect(state().items).toHaveLength(2))
  expect(await screen.findByRole('heading', { name: 'Destinations', level: 1 })).toBeTruthy()
})

test('tests and makes a batch export', async () => {
  const { user, state } = open('/project/1/batch_exports/new')
  await user.type(await screen.findByLabelText('Name'), 'Archive')
  await user.type(screen.getByLabelText('Bucket'), 'missing')
  await user.type(screen.getByLabelText('Access key'), 'key')
  await user.type(screen.getByLabelText('Secret key'), 'secret')
  await user.click(screen.getByRole('button', { name: 'Test the connection' }))
  expect(await screen.findByText('The bucket does not exist.')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Create export' }))
  expect(await screen.findByRole('heading', { name: 'Archive', level: 1 })).toBeTruthy()
  expect(state().exports.at(-1)).toMatchObject({ bucket: 'missing', interval: 'day', format: 'parquet', enabled: true, ends_at: null })
})

test('writes older files with a backfill, and stops it', async () => {
  const { user, state } = open('/project/1/batch_exports/e1?tab=backfills')
  await user.click(await screen.findByRole('button', { name: 'Start backfill' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Start backfill' }))
  await user.type(dialog.getByLabelText('Start date'), '2026-12-01')
  await user.type(dialog.getByLabelText('End date'), '2026-12-10')
  await user.click(dialog.getByRole('button', { name: 'Schedule runs' }))
  expect(await screen.findByText('(0/10 runs)')).toBeTruthy()
  // The last day is part of it.
  expect(state().backfills[0]).toMatchObject({ data_from: '2026-12-01T00:00:00.000Z', data_to: '2026-12-11T00:00:00.000Z' })
  await user.click(screen.getByRole('button', { name: 'Cancel backfill' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Cancel backfill' }))
  await waitFor(() => expect(state().backfills[0]?.status).toBe('cancelled'))
})

test('retries and cancels runs', async () => {
  const { user, state } = open('/project/1/batch_exports/e1?tab=runs')
  const table = await screen.findByRole('table', { name: 'Files' })
  expect(await within(table).findByText('The store refused it: SlowDown.')).toBeTruthy()
  await user.click(within(table).getByRole('button', { name: 'Cancel run' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Cancel run' }))
  await waitFor(() => expect(state().runs.find(({ id }) => id === 3)?.status).toBe('cancelled'))
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull())
  await user.click(within(table).getAllByRole('button', { name: 'Retry export' }).at(-1) as HTMLElement)
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Retry' }))
  await waitFor(() => expect(state().runs.find(({ id }) => id === 2)?.status).toBe('waiting'))
})

test('old addresses lead to destinations and exports', async () => {
  const to = (path: string) => findRedirect(path, redirects)
  expect(to('functions/abc')).toBe('destinations/abc')
  expect(to('functions/new/template-slack')).toBe('destinations/new')
  expect(to('pipeline/batch-exports/1/runs')).toBe('batch_exports/1')
  expect(to('pipeline/new/destination')).toBe('destinations/new')
  expect(to('pipeline/new/destination/template-webhook')).toBe('destinations/new')
  expect(to('data-management/destinations')).toBe('destinations')
  const { router } = open('/project/1/destinations/hog-a1')
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/destinations/a1'))
})

test('asks about the past with the same filters', () => {
  const plan = { type: 'event' as const, key: 'plan', operator: 'exact' as const, value: ['pro'] }
  expect(volumeQuery({ events: [{ id: 'a', properties: [plan] }], actions: [{ id: 3, name: 'Buys' }], filter_test_accounts: true })).toMatchObject({
    filterTestAccounts: true,
    series: [
      { kind: 'EventsNode', event: 'a', properties: [plan] },
      { kind: 'ActionsNode', id: 3 },
    ],
  })
  expect(volumeQuery({}).series).toEqual([{ kind: 'EventsNode', event: null, name: 'All events' }])
})

test('reads the event of a test, and says what is wrong with it', () => {
  expect(readEvent('{"event":"a"}')).toEqual({ event: 'a', distinct_id: '', properties: {}, person: { properties: {} } })
  expect(() => readEvent('{')).toThrow('not valid JSON')
  expect(() => readEvent('null')).toThrow('needs a name')
  expect([0, 999, 1500, 9_812_334].map(formatBytes)).toEqual(['0 B', '999 B', '1.5 KB', '9.8 MB'])
})

test('inputs become text and back', () => {
  const field = (key: string, type: 'json' | 'dictionary' | 'string', secret = false) => ({
    key,
    type,
    label: key,
    description: '',
    required: false,
    secret,
    default: null,
    issue_default: null,
    choices: [],
  })
  const fields = [field('body', 'json'), field('headers', 'dictionary'), field('token', 'string', true)]
  const saved = { body: { a: ['{event.event}'] }, headers: { 'X-A': 'b: c' }, token: { secret: true } }
  const texts = toTexts(fields, saved)
  expect(texts['token']).toBe('')
  expect(toInputs(fields, texts, saved)).toEqual(saved)
  expect(toInputs(fields, { ...texts, token: 'new' }, saved)['token']).toBe('new')
  expect(Object.keys(findMistakes(fields, { body: '{', headers: 'no colon', token: '' }))).toEqual(['body', 'headers'])
})

/** With something that came from PostHog and is off. */
function openMoved(path: string, change: (state: ReturnType<typeof destinations>) => void) {
  let world: World | undefined
  const app = renderApp(path, (created) => {
    world = created
    change(destinations(created))
  })
  return { ...app, state: () => destinations(world as World) }
}

test('says what to finish on a destination that was moved, and starts it', async () => {
  const { user, state } = openMoved('/project/1/destinations/a1', ({ items }) =>
    Object.assign(items[0] ?? {}, { enabled: false, moved_note: 'It posted to #general. Enter the address.' }),
  )
  const note = await screen.findByText(/It posted to #general/)
  expect(screen.getByText('Moved, off')).toBeTruthy()
  await user.click(within(note.parentElement as HTMLElement).getByRole('button', { name: 'Switch on' }))
  await waitFor(() => expect(state().items[0]?.enabled).toBe(true))
  await waitFor(() => expect(screen.queryByText(/It posted to #general/)).toBeNull())
})

test('does not offer to start what the end of the move starts', async () => {
  openMoved('/project/1/destinations/a1', ({ items }) =>
    Object.assign(items[0] ?? {}, { enabled: false, moved_note: 'It waits. `migrate cutover --finish` starts it.' }),
  )
  const note = await screen.findByText(/It waits/)
  expect(within(note.parentElement as HTMLElement).queryByRole('button')).toBeNull()
})

test('a batch export that was moved asks for its key and starts with one button', async () => {
  const { user, state } = openMoved('/project/1/batch_exports/e1', ({ exports }) =>
    Object.assign(exports[0] ?? {}, { enabled: false, needs_key: true, moved_note: 'Check the folder.' }),
  )
  const note = await screen.findByText(/Check the folder/)
  expect(screen.getAllByPlaceholderText('It did not come along from PostHog.').length).toBeGreaterThan(0)
  await user.click(within(note.parentElement as HTMLElement).getByRole('button', { name: 'Switch on' }))
  await waitFor(() => expect(state().exports[0]?.enabled).toBe(true))
})

test('a part of the chart that was dragged over goes to the end of its last bar', () => {
  expect(spanOf('2026-01-01 08:00:00', '2026-01-01 23:00:00', 'hour')).toEqual(['2026-01-01T08:00:00', '2026-01-01T23:59:59'])
  expect(spanOf('2026-01-01', '2026-01-03', 'day')).toEqual(['2026-01-01', '2026-01-03'])
})

test('sends again after so many events', async () => {
  const { user, state } = open('/project/1/destinations/a1')
  const pick = async (box: string, option: string) => {
    await user.click(await screen.findByRole('combobox', { name: box }))
    await user.click(await screen.findByRole('option', { name: option }))
  }
  await pick('Trigger options', 'Run once per person per interval')
  await pick('Or until', '1,000 events')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(state().items[0]?.masking).toEqual({ by: 'person', seconds: 1800, events: 1000 }))
  await pick('Trigger options', 'Run once per person per day (UTC)')
  expect(screen.queryByRole('combobox', { name: 'Or until' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(state().items[0]?.masking).toEqual({ by: 'person', seconds: null }))
})

test('another text for some events, also in the test', async () => {
  const { user, state, world } = open('/project/1/destinations/a1')
  await user.click(await screen.findByRole('button', { name: 'Add mapping' }))
  const mapping = within(screen.getByRole('group', { name: 'Mapping 1' }))
  const text = mapping.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message' })
  // It starts with the text for all events, and may not be empty.
  expect(text.value).toBe('{person.name} signed up')
  expect(mapping.queryByLabelText('Webhook address')).toBeNull()
  await user.clear(text)
  await user.click(screen.getByRole('button', { name: 'Start testing' }))
  await screen.findByLabelText('Event to test with')
  await user.click(screen.getByRole('button', { name: 'Send a test' }))
  expect(await mapping.findByText('This must not be empty.')).toBeTruthy()
  await user.type(text, 'Hooray')
  await user.click(screen.getByRole('button', { name: 'Send a test' }))
  await screen.findByText('It worked with “signed_up”.')
  const mappings = [{ filters: { properties: [] }, inputs: { text: 'Hooray' } }]
  expect(world.requests.findLast(({ path }) => path.endsWith('/destinations/test'))?.body).toMatchObject({ mappings })
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(state().items[0]?.mappings).toEqual(mappings))
})

test('mappings keep only what differs, and never a secret', () => {
  const field = (key: string, more = {}) => ({ key, type: 'text' as const, label: key, description: '', required: true, secret: false, default: null, issue_default: null, choices: [], ...more })
  const fields = [field('url'), field('token', { secret: true }), field('text'), field('title')]
  const saved = [{ filters: { events: [{ id: 'paid' }] }, inputs: { text: 'Paid' } }]
  const drafts = draftsOf(fields, saved)
  expect(drafts).toMatchObject([{ texts: { text: 'Paid' } }])
  expect(toMappings(fields, drafts)).toEqual([{ filters: { events: [{ id: 'paid' }], properties: [] }, inputs: { text: 'Paid' } }])
  expect(toMappings(fields, [{ key: 0, filters: {}, texts: { url: 'https://b.example', token: 'x', title: 'Hi' } }])).toEqual([{ filters: { properties: [] }, inputs: { title: 'Hi' } }])
  expect(findMappingMistakes(fields, [{ key: 4, filters: {}, texts: { text: ' ' } }])).toEqual({ 4: { text: 'This must not be empty.' } })
  expect(describeEvents({ events: [{ id: 'paid' }, { id: '$error_tracking_issue_created' }], actions: [{ id: 3, name: 'Bought' }], properties: [{ type: 'event', key: 'a', operator: 'is_set' }] })).toBe('paid, New error, Bought with 1 filter')
  expect(describeEvents({})).toBe('All events')
})
