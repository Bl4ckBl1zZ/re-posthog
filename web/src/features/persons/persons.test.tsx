import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { replay } from '@/features/replay/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { personsExportUrl } from './api'
import { makePerson, people } from './mock'
import { readValue } from './values'

const ADA = makePerson(1, 'ada').uuid
const GRACE = makePerson(2, 'grace').uuid
const PERSON = `/api/projects/1/persons/${ADA}/`

const row = async (table: string, name: string | RegExp) =>
  within(await screen.findByRole('table', { name: table })).findByRole('row', { name })

test('lists persons, loads more and searches', async () => {
  const { user, router, world } = renderApp('/project/1/persons')
  const link = await screen.findByRole('link', { name: /ada@example.com/ })
  expect(link.getAttribute('href')).toBe(`/project/1/persons/${ADA}`)
  expect(screen.queryByText('visitor-30')).toBeNull()
  await user.click(screen.getByRole('button', { name: /more/i }))
  expect((await screen.findAllByText('visitor-30')).length).toBeGreaterThan(0)
  await user.type(screen.getByLabelText('Search persons'), 'grace')
  await waitFor(() => expect(screen.queryByText('ada@example.com')).toBeNull())
  expect(router.state.location.search).toEqual({ q: 'grace' })
  await user.type(screen.getByLabelText('Search persons'), 'xyz')
  expect(await screen.findByText('Nobody found')).toBeTruthy()
  expect(world.requests.some(({ query }) => query.includes('search=grace'))).toBe(true)
})

test('filters from the address reach the server', async () => {
  const filters = [{ type: 'person', key: 'plan', value: ['free'], operator: 'exact' }]
  const { world } = renderApp(`/project/1/persons?filters=${encodeURIComponent(JSON.stringify(filters))}`)
  expect(await screen.findByText('grace@example.com')).toBeTruthy()
  expect(screen.queryByText('ada@example.com')).toBeNull()
  const list = world.requests.find(({ path }) => path === '/api/projects/1/persons/')
  expect(JSON.parse(new URLSearchParams(list?.query).get('properties') ?? '')).toEqual(filters)
})

test('adds, changes and removes a property', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}`)
  const table = 'Properties of ada@example.com'
  await user.click(within(await row(table, /seats/)).getByRole('button', { name: 'Change seats' }))
  const box = screen.getByLabelText('Value')
  await user.clear(box)
  await user.type(box, 'many')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('This is not a number.')).toBeTruthy()
  await user.clear(box)
  await user.type(box, '7')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await row(table, /seats 7/)).toBeTruthy()
  expect(sent(world, 'POST', `${PERSON}update_property/`)).toEqual([{ key: 'seats', value: 7 }])

  await user.click(await screen.findByRole('button', { name: 'Add property' }))
  await user.type(screen.getByLabelText(/^Name/), 'city')
  await user.type(screen.getByLabelText('Value'), 'Berlin')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await row(table, /city Berlin/)).toBeTruthy()

  await user.click(await screen.findByRole('button', { name: 'Remove plan' }))
  await user.click(await screen.findByRole('button', { name: 'Remove property' }))
  await waitFor(() => expect(screen.queryByRole('row', { name: /^plan/ })).toBeNull())
  expect(sent(world, 'POST', `${PERSON}delete_property/`)).toEqual([{ $unset: 'plan' }])
})

test('shows why a change was refused', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: 'Change seats' }))
  world.intercept = ({ method }) =>
    method === 'POST' ? fail(403, 'permission_denied', 'You can only look at this project.') : undefined
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('You can only look at this project.')).toBeTruthy()
})

test('shows events, recordings, cohorts and flags of a person', async () => {
  const { user, router } = renderApp(`/project/1/persons/${ADA}`, (world) => {
    const [recording] = replay(world).recordings
    if (recording) Object.assign(recording, { id: 'recording-1', person_id: ADA, recording_duration: 83 })
  })
  await user.click(await screen.findByRole('tab', { name: 'Events' }))
  await user.click(await screen.findByRole('button', { name: 'order placed' }))
  expect(await screen.findByText(/"amount": 30/)).toBeTruthy()
  await user.keyboard('{Escape}')
  await user.click(await screen.findByRole('tab', { name: 'Recordings' }))
  const recording = await row('Recordings of ada@example.com', /00:01:23/)
  expect(within(recording).getByRole('link').getAttribute('href')).toBe('/project/1/replay/recording-1')
  await user.click(screen.getByRole('tab', { name: 'Cohorts' }))
  expect((await screen.findByRole('link', { name: 'Paying customers' })).getAttribute('href')).toBe('/project/1/cohorts/8')
  await user.click(screen.getByRole('tab', { name: 'Feature flags' }))
  expect(await row('Feature flags of ada@example.com', /new-checkout test Matched condition set 1/)).toBeTruthy()
  expect(await row('Feature flags of ada@example.com', /old-menu Off no_condition_match/)).toBeTruthy()
  expect(router.state.location.search).toEqual({ tab: 'flags' })
})

test('splits ids off, but never all of them', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}?tab=ids`)
  for (const name of ['user-1', 'anonymous-1', 'anonymous-2']) await user.click(await screen.findByRole('checkbox', { name }))
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'One ID must stay' }).disabled).toBe(true)
  await user.click(screen.getByRole('checkbox', { name: 'user-1' }))
  await user.click(screen.getByRole('button', { name: 'Split off' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Split off' }))
  await waitFor(() => expect(screen.queryByText('anonymous-1')).toBeNull())
  expect(sent(world, 'POST', `${PERSON}split/`)).toEqual([{ distinct_ids_to_split: ['anonymous-1', 'anonymous-2'] }])
})

test('merges another person', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: 'Merge' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.click(dialog.getByLabelText('Other person'))
  await user.click(await screen.findByRole('option', { name: /grace@example.com/ }))
  await user.click(dialog.getByRole('button', { name: 'Merge' }))
  expect(await screen.findByRole('tab', { name: 'Distinct IDs (4)' })).toBeTruthy()
  expect(sent(world, 'POST', `${PERSON}merge/`)).toEqual([{ ids: [GRACE] }])
})

test('deletes a person with its events', async () => {
  const { user, world, router } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('checkbox', { name: /Delete all events too/ }))
  await user.click(screen.getByRole('button', { name: 'Delete person' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/persons'))
  expect(world.requests.find(({ method }) => method === 'DELETE')?.query).toBe('?delete_events=true')
  expect(people(world).persons.some(({ uuid }) => uuid === ADA)).toBe(false)
})

test('finds a person by distinct id, and says when there is none', async () => {
  const { router } = renderApp('/project/1/person/anonymous-1')
  await waitFor(() => expect(router.state.location.pathname).toBe(`/project/1/persons/${ADA}`))
  await router.navigate({ to: '/project/$teamId/person/$distinctId', params: { teamId: 1, distinctId: 'nobody' } })
  expect(await screen.findByText('There is no person with this ID')).toBeTruthy()
})

test('a person of another project does not exist here', async () => {
  renderApp(`/project/7/persons/${ADA}`)
  expect(await screen.findByText('This person does not exist')).toBeTruthy()
})

test('groups by type, with a page for each', async () => {
  const { user, router, world } = renderApp('/project/1/groups')
  expect(await screen.findByRole('heading', { name: 'Companies' })).toBeTruthy()
  await user.click(await screen.findByRole('link', { name: /globex/ }))
  expect(await screen.findByRole('heading', { name: 'globex/eu' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Add property' }))
  await user.type(screen.getByLabelText(/^Name/), 'name')
  await user.type(screen.getByLabelText('Value'), 'Globex')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Globex' })).toBeTruthy()
  expect(world.requests.find(({ method }) => method === 'POST')?.query).toBe('?group_type_index=0&group_key=globex%2Feu')
  await user.click(await screen.findByRole('tab', { name: 'People' }))
  expect((await screen.findByRole('link', { name: /ada@example.com/ })).getAttribute('href')).toBe(`/project/1/persons/${ADA}`)
  const asked = () => world.requests.filter(({ body }) => JSON.stringify(body ?? '').includes('properties.email, properties.name')).length
  const before = asked()
  await user.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(asked()).toBe(before + 1))
  await router.navigate({ href: '/project/1/groups/0/unknown' })
  expect(await screen.findByText('This group does not exist')).toBeTruthy()
})

test('renames a group type', async () => {
  const { user, world } = renderApp('/project/1/groups/0')
  await user.click(await screen.findByRole('button', { name: 'Rename type' }))
  const box = await screen.findByLabelText('Several')
  await user.clear(box)
  await user.type(box, 'Customers')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() =>
    expect(world.requests.find(({ method }) => method === 'PATCH')?.body).toEqual([
      { group_type_index: 0, name_singular: 'Company', name_plural: 'Customers' },
    ]),
  )
})

test('shows nobody twice who is in two pages', async () => {
  const { user, world } = renderApp('/project/1/persons')
  expect((await screen.findAllByText('visitor-25')).length).toBeGreaterThan(0)
  // Everybody moves one down, so the last one of this page is the first of the next one.
  people(world).persons.unshift(makePerson(99, 'new@example.com'))
  await user.click(screen.getByRole('button', { name: /more/i }))
  await screen.findAllByText('visitor-30')
  expect(screen.getAllByRole('checkbox', { name: 'Select visitor-25' })).toHaveLength(1)
})

test('reads typed values', () => {
  expect(readValue('number', ' ')).toHaveProperty('problem')
  expect(readValue('json', '{')).toHaveProperty('problem')
  expect(readValue('json', '[1]')).toEqual({ value: [1] })
  expect(readValue('boolean', 'true')).toEqual({ value: true })
  expect(readValue('text', '5')).toEqual({ value: '5' })
})

test('deletes several persons at once, with their events', async () => {
  const { user, world } = renderApp('/project/1/persons')
  await user.click(await screen.findByRole('checkbox', { name: 'Select ada@example.com' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select grace@example.com' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select visitor-3' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select visitor-3' }))
  expect(screen.getByText('2 persons selected')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('checkbox', { name: /Delete all their events too/ }))
  await user.click(screen.getByRole('button', { name: 'Delete 2 persons' }))
  await waitFor(() => expect(screen.queryByText('ada@example.com')).toBeNull())
  expect(sent(world, 'POST', '/api/projects/1/persons/bulk_delete/')).toEqual([{ ids: [ADA, GRACE], delete_events: true }])
  expect(screen.queryByText(/ selected$/)).toBeNull()
})

test('exports what the list shows', () => {
  const filters = [{ type: 'person', key: 'plan', operator: 'exact', value: ['pro'] }] as const
  const url = new URL(personsExportUrl(1, { search: 'a&b', filters: filters.map((filter) => ({ ...filter, value: ['pro'] })) }), 'http://x')
  expect(url.pathname).toBe('/api/projects/1/persons/export/')
  expect(url.searchParams.get('search')).toBe('a&b')
  expect(JSON.parse(url.searchParams.get('properties') ?? '')).toEqual(filters)
  expect(personsExportUrl(1)).toBe('/api/projects/1/persons/export/')
})

test('lists the groups of a person', async () => {
  renderApp(`/project/1/persons/${ADA}?tab=groups`)
  const link = await screen.findByRole('link', { name: 'Globex' })
  expect(link.getAttribute('href')).toBe('/project/1/groups/0/globex%2Feu')
})
