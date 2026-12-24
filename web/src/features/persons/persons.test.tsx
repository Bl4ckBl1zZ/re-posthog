import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { groupColumns } from '@/features/events/kinds'
import { makeView, savedViews } from '@/features/events/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { chooseInSubmenu } from '@/testing/submenu'
import { sent } from '@/testing/world'

import { personsExportUrl } from './api'
import { cohortQuery } from './persons-table'
import { makePerson, people } from './mock'
import { readTyped } from './values'

const ADA = makePerson(1, 'ada').uuid
const GRACE = makePerson(2, 'grace').uuid
const PERSON = `/api/projects/1/persons/${ADA}/`

const row = async (table: string, name: string | RegExp) =>
  within(await screen.findByRole('table', { name: table })).findByRole('row', { name })

test('lists persons, loads more and searches', async () => {
  const { user, router, world } = renderApp('/project/1/persons')
  // A link that opens a card first.
  const link = await screen.findByRole('button', { name: 'ada@example.com' })
  expect(link.getAttribute('href')).toBe(`/project/1/persons/${ADA}`)
  expect(await screen.findByText('30 persons')).toBeTruthy()
  expect(screen.queryByText('user-30')).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  expect((await screen.findAllByText('user-30')).length).toBeGreaterThan(0)
  await user.type(screen.getByLabelText('Search persons'), 'grace')
  await waitFor(() => expect(screen.queryByText('ada@example.com')).toBeNull())
  await waitFor(() => expect(router.state.location.search).toMatchObject({ q: 'grace' }))
  await user.type(screen.getByLabelText('Search persons'), 'xyz')
  expect(await screen.findByText('No persons found')).toBeTruthy()
  expect(world.requests.some(({ query }) => query.includes('search=grace'))).toBe(true)
})

test('sorts by a property, and adds what the list does not have', async () => {
  const { user, router, world } = renderApp('/project/1/persons?columns=["person_display_name","properties.plan"]')
  const table = within(await screen.findByRole('table', { name: 'Persons' }))
  await user.click(table.getByRole('button', { name: 'plan' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Sort ascending' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sort: 'properties.plan', ascending: true }))
  const lists = () => world.requests.filter(({ path }) => path === '/api/projects/1/persons/')
  await waitFor(() => expect(new URLSearchParams(lists().at(-1)?.query).get('order_by')).toBe('properties.plan ASC'))
  await user.click(screen.getByRole('button', { name: 'Views' }))
  await user.click(await screen.findByRole('menuitem', { name: 'With last seen' }))
  expect(await screen.findByRole('columnheader', { name: /Last seen/ })).toBeTruthy()
  await waitFor(() => expect(sent(world, 'POST', '/api/environments/1/query/').some(({ query }) => String((query as { query?: string }).query).includes('person_id IN {ids}'))).toBe(true))
})

test('a session ID leads to its recording', async () => {
  renderApp('/project/1/persons?q=0195ffff-0000-7000-8000-000000000001')
  expect(await screen.findByText(/Looking for a session/)).toBeTruthy()
  expect(screen.getByRole('link', { name: 'View recording' }).getAttribute('href')).toBe('/project/1/replay/0195ffff-0000-7000-8000-000000000001')
})

test('keeps the list as a cohort', () => {
  expect(cohortQuery('', [])).toEqual({ kind: 'HogQLQuery', query: 'SELECT id AS person_id FROM persons WHERE {filters}', filters: { properties: [] } })
  expect(cohortQuery('50%', [])).toMatchObject({ values: { search: '50%', pattern: '%50\\%%' } })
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
  await user.click(within(await row(table, /seats/)).getByRole('button', { name: /^Change seats/ }))
  const box = screen.getByLabelText('New value of seats')
  await user.clear(box)
  await user.type(box, '7{Enter}')
  await waitFor(() => expect(screen.getByRole('button', { name: /^Change seats/ }).textContent).toContain('7'))
  expect(sent(world, 'POST', `${PERSON}update_property/`)).toEqual([{ key: 'seats', value: 7 }])

  await user.click(await screen.findByRole('button', { name: 'New property' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Add new property' }))
  await user.type(dialog.getByLabelText('Key'), 'city')
  await user.type(dialog.getByLabelText('Value'), 'Berlin')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  expect((await screen.findByRole('button', { name: /^Change city/ })).textContent).toContain('Berlin')

  await user.click(await screen.findByRole('button', { name: 'Delete plan' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(screen.queryByRole('row', { name: /^plan/ })).toBeNull())
  expect(sent(world, 'POST', `${PERSON}delete_property/`)).toEqual([{ $unset: 'plan' }])
})

test('shows why a change was refused', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: /^Change seats/ }))
  world.intercept = ({ method, path }) =>
    method === 'POST' && path.endsWith('/update_property/') ? fail(403, 'permission_denied', 'You can only look at this project.') : undefined
  await user.type(screen.getByLabelText('New value of seats'), '0{Enter}')
  expect(await screen.findByText('You can only look at this project.')).toBeTruthy()
})

test('shows events, cohorts and flags of a person', async () => {
  const { user, router, world } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('tab', { name: 'Events' }))
  await user.click((await screen.findAllByRole('button', { name: 'Show more' }))[0]!)
  expect(await screen.findByRole('tab', { name: 'Metadata' })).toBeTruthy()
  const events = sent(world, 'POST', '/api/environments/1/query/').map(({ query }) => query as Record<string, unknown>)
  expect(events.find(({ kind }) => kind === 'EventsQuery')).toMatchObject({ personId: ADA, after: '-24h' })
  // Every row would have the same person.
  expect(screen.queryByRole('columnheader', { name: 'Person' })).toBeNull()
  await user.click(screen.getByRole('tab', { name: 'Cohorts' }))
  expect((await screen.findByRole('link', { name: 'Paying customers' })).getAttribute('href')).toBe('/project/1/cohorts/8')
  await user.click(screen.getByRole('tab', { name: 'Feature flags' }))
  const flags = 'Feature flags of ada@example.com'
  expect(await row(flags, /new-checkout .*test Matched\s*Matched condition set 1/)).toBeTruthy()
  expect(await row(flags, /old-menu .*false Not matched/)).toBeTruthy()
  expect(router.state.location.search).toMatchObject({ tab: 'flags' })
})

test('exceptions and survey answers are lists of events', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}?tab=exceptions`)
  const asked = () => sent(world, 'POST', '/api/environments/1/query/').map(({ query }) => query as Record<string, unknown>).filter(({ kind }) => kind === 'EventsQuery')
  await waitFor(() => expect(asked().at(-1)).toMatchObject({ event: '$exception', personId: ADA, after: '-24h' }))
  await user.click(screen.getByRole('tab', { name: 'Surveys' }))
  await waitFor(() => expect(asked().at(-1)).toMatchObject({ event: 'survey sent', personId: ADA, after: '-90d' }))
  expect(screen.queryByRole('combobox', { name: 'Event or action' })).toBeNull()
})

test('splits ids off, but never all of them', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: 'Split IDs' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Split IDs' }))
  await user.click(dialog.getByRole('radio', { name: /Extract specific distinct IDs/ }))
  for (const name of ['user-1', 'anonymous-1', 'anonymous-2']) await user.click(await dialog.findByRole('checkbox', { name }))
  await user.click(dialog.getByRole('button', { name: 'Split' }))
  expect(sent(world, 'POST', `${PERSON}split/`)).toEqual([])
  await user.click(dialog.getByRole('checkbox', { name: 'user-1' }))
  await user.click(dialog.getByRole('button', { name: 'Split' }))
  await waitFor(() => expect(sent(world, 'POST', `${PERSON}split/`)).toEqual([{ distinct_ids_to_split: ['anonymous-1', 'anonymous-2'] }]))
  // With one ID there is nothing left to split.
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Split IDs' })).toBeNull())
})

test('merges another person', async () => {
  const { user, world } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: 'Merge' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.click(dialog.getByLabelText('Other person'))
  await user.click(await screen.findByRole('option', { name: /grace@example.com/ }))
  await user.click(dialog.getByRole('button', { name: 'Merge' }))
  expect(await screen.findByRole('button', { name: '+3' })).toBeTruthy()
  expect(sent(world, 'POST', `${PERSON}merge/`)).toEqual([{ ids: [GRACE] }])
})

test('deletes a person with events and recordings', async () => {
  const { user, world, router } = renderApp(`/project/1/persons/${ADA}`)
  await user.click(await screen.findByRole('button', { name: 'Delete person' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  await user.click(dialog.getByRole('checkbox', { name: 'Also delete all corresponding events.' }))
  await user.click(dialog.getByRole('checkbox', { name: 'Also delete all corresponding recordings.' }))
  await user.click(dialog.getByRole('button', { name: 'Delete person' }))
  expect(world.requests.some(({ method }) => method === 'DELETE')).toBe(false)
  await user.type(dialog.getByRole('textbox'), 'delete')
  await user.click(dialog.getByRole('button', { name: 'Delete person' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/persons'))
  expect(world.requests.find(({ method }) => method === 'DELETE')?.query).toBe('?delete_events=true&delete_recordings=true')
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
  const related = within(await screen.findByRole('table', { name: 'People of globex/eu' }))
  expect((await related.findByRole('button', { name: 'ada@example.com' })).getAttribute('href')).toBe(`/project/1/persons/${ADA}`)
  await user.click(screen.getByRole('tab', { name: 'Properties' }))
  await user.click(await screen.findByRole('button', { name: 'New property' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Add new property' }))
  await user.type(dialog.getByLabelText('Key'), 'name')
  await user.type(dialog.getByLabelText('Value'), 'Globex')
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Globex' })).toBeTruthy()
  expect(world.requests.find(({ path }) => path.endsWith('/groups/update_property/'))?.query).toBe('?group_type_index=0&group_key=globex%2Feu')
  await user.click(screen.getByRole('tab', { name: 'Events' }))
  await waitFor(() =>
    expect(sent(world, 'POST', '/api/environments/1/query/').at(-1)?.query).toMatchObject({ kind: 'EventsQuery', fixedProperties: [{ type: 'group', key: '$group_key', value: 'globex/eu' }] }),
  )
  await router.navigate({ href: '/project/1/groups/0/unknown' })
  expect(await screen.findByText('This group does not exist')).toBeTruthy()
})

test('groups are sorted and filtered by properties, and have views', async () => {
  const filters = [{ type: 'group', key: 'employees', group_type_index: 0, operator: 'exact', value: [40] }]
  const { user, router, world } = renderApp(`/project/1/groups/0?filters=${encodeURIComponent(JSON.stringify(filters))}`, (start) => {
    savedViews(start).views = [makeView('g1', { context: 'groups:0', name: 'Large', columns: ['name', 'properties.employees'], order_by: ['properties.employees DESC'] })]
  })
  expect(await screen.findByRole('link', { name: 'Acme' })).toBeTruthy()
  expect(screen.queryByRole('link', { name: /globex/ })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Views' }))
  await user.click(await screen.findByRole('menuitem', { name: /Large/ }))
  await chooseInSubmenu('Apply')
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sort: 'properties.employees', view: 'g1' }))
  expect(await screen.findByRole('link', { name: /globex/ })).toBeTruthy()
  const last = world.requests.findLast(({ path }) => path === '/api/projects/1/groups/')
  expect(new URLSearchParams(last?.query).get('order_by')).toBe('properties.employees DESC')
})

test('a list of groups offers only properties of its own type', () => {
  const accept = groupColumns(1).accept
  expect(accept?.({ group: 'group_properties', name: 'plan', value: 'plan', groupTypeIndex: 1 })).toBe(true)
  expect(accept?.({ group: 'group_properties', name: 'plan', value: 'plan', groupTypeIndex: 0 })).toBe(false)
  expect(accept?.({ group: 'sql', name: 'key', value: 'key' })).toBe(true)
})

test('the box to search in shows what the list remembers', async () => {
  localStorage.setItem('list:1:persons', JSON.stringify({ q: 'grace' }))
  const { router } = renderApp('/project/1/persons')
  await waitFor(() => expect(screen.getByLabelText<HTMLInputElement>('Search persons').value).toBe('grace'))
  expect(router.state.location.search).toMatchObject({ q: 'grace' })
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
  expect((await screen.findAllByText('user-25')).length).toBeGreaterThan(0)
  // Everybody moves one down, so the last one of this page is the first of the next one.
  people(world).persons.unshift(makePerson(99, 'new@example.com'))
  await user.click(screen.getByRole('button', { name: /more/i }))
  await screen.findAllByText('user-30')
  expect(screen.getAllByRole('checkbox', { name: 'Select visitor-25' })).toHaveLength(1)
})

test('reads typed values', () => {
  expect(['5', 'true', 'null', 'Berlin'].map(readTyped)).toEqual([5, true, null, 'Berlin'])
})

test('deletes several persons at once, with their events', async () => {
  const { user, world } = renderApp('/project/1/persons')
  await user.click(await screen.findByRole('checkbox', { name: 'Select ada@example.com' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select grace@example.com' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select visitor-3' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select visitor-3' }))
  const bar = within(screen.getByRole('group', { name: 'Selected rows' }))
  expect(bar.getByText('2 items selected')).toBeTruthy()
  await user.click(bar.getByRole('button', { name: 'Delete' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  await user.click(dialog.getByRole('checkbox', { name: 'Also delete all corresponding events.' }))
  await user.type(dialog.getByRole('textbox'), 'delete')
  await user.click(dialog.getByRole('button', { name: 'Delete 2 persons' }))
  await waitFor(() => expect(screen.queryByText('ada@example.com')).toBeNull())
  expect(sent(world, 'POST', '/api/projects/1/persons/bulk_delete/')).toEqual([{ ids: [ADA, GRACE], delete_events: true, delete_recordings: false }])
  expect(screen.queryByRole('group', { name: 'Selected rows' })).toBeNull()
})

test('exports what the list shows', () => {
  const filters = [{ type: 'person', key: 'plan', operator: 'exact', value: ['pro'] }] as const
  const url = new URL(personsExportUrl(1, { search: 'a&b', filters: filters.map((filter) => ({ ...filter, value: ['pro'] })) }), 'http://x')
  expect(url.pathname).toBe('/api/projects/1/persons/export/')
  expect(url.searchParams.get('search')).toBe('a&b')
  expect(JSON.parse(url.searchParams.get('properties') ?? '')).toEqual(filters)
  expect(personsExportUrl(1)).toBe('/api/projects/1/persons/export/')
  const some = new URL(personsExportUrl(1, { columns: ['id', 'properties.plan'] }), 'http://x')
  expect(JSON.parse(some.searchParams.get('columns') ?? '')).toEqual(['id', 'properties.plan'])
})

test('lists the groups of a person', async () => {
  renderApp(`/project/1/persons/${ADA}?tab=groups`)
  const link = await screen.findByRole('link', { name: 'Globex' })
  expect(link.getAttribute('href')).toBe('/project/1/groups/0/globex%2Feu')
})
