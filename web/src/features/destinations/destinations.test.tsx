import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import type { World } from '@/testing/world'

import { findMistakes, toInputs, toTexts } from './inputs'
import { destinations } from './mock'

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
  await user.click(screen.getByRole('tab', { name: 'Batch exports' }))
  expect(await screen.findByText('Data lake')).toBeTruthy()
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
  const { user, state } = open('/project/1/destinations/a1')
  const text = await screen.findByRole('textbox', { name: 'Message' })
  await user.clear(text)
  await user.type(text, 'Hello')
  await user.click(screen.getByRole('button', { name: 'Send a test' }))
  expect(await screen.findByText(/It worked with the last "signed_up" event/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(state().items[0]?.inputs).toEqual({ url: { secret: true }, text: 'Hello' }))
})

test('shows deliveries and sends failed ones again', async () => {
  const { user, state } = open('/project/1/destinations/a1?tab=deliveries&status=failed')
  expect(await screen.findByText('The other side refused it: status 404.')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Send all failed again' }))
  expect(await screen.findByText('1 event will be sent again')).toBeTruthy()
  expect(state().deliveries.filter(({ status }) => status === 'pending')).toHaveLength(1)
})

test('switches one on again and deletes it', async () => {
  const { user, state } = open('/project/1/destinations/b2')
  expect(await screen.findByText(/The last 50 attempts failed/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Switch on' }))
  expect(await screen.findByRole('button', { name: 'Switch off' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete destination' }))
  await waitFor(() => expect(state().items).toHaveLength(1))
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
  expect(state().exports.at(-1)).toMatchObject({ bucket: 'missing', interval: 'day', format: 'parquet' })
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
