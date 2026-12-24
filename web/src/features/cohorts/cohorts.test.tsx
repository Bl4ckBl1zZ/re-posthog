import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { cohorts } from './mock'

/** The two persons of the mock are all there are, whatever is asked for. */
function withPersons(world: World) {
  const { members } = cohorts(world)
  world.intercept = ({ method, path }) => {
    if (method !== 'GET' || path !== '/api/projects/1/persons/') return undefined
    const results = members.map(({ id, ...member }, index) => ({ ...member, uuid: id, id: index + 1, is_identified: true }))
    return Response.json({ count: results.length, next: null, previous: null, results })
  }
}

/** The menu at the end of the row of a cohort. */
const menuOf = async (name: string) => within((await screen.findByRole('link', { name })).closest('tr') as HTMLElement).getByRole('button', { name: 'More' })

test('lists cohorts, and says why one cannot be deleted', async () => {
  const { user } = renderApp('/project/1/cohorts')
  expect(await screen.findByRole('link', { name: 'Trial users' })).toBeTruthy()
  const tabs = within(screen.getByRole('navigation', { name: 'People and groups' }))
  expect(tabs.getByRole('link', { name: 'Cohorts' }).getAttribute('aria-current')).toBe('page')
  expect(screen.getByRole('cell', { name: '1,204' })).toBeTruthy()
  await user.click(await menuOf('Paying customers'))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete cohort' }))
  const dialog = await screen.findByRole('dialog', { name: 'Delete cohort?' })
  const blocker = await within(dialog).findByRole('link', { name: 'Trial users' })
  expect(blocker.getAttribute('href')).toBe('/project/1/cohorts/12')
  expect(within(dialog).getByRole('button', { name: 'Delete cohort' })).toHaveProperty('disabled', true)
})

test('deletes a cohort that nothing uses, and brings it back', async () => {
  const { user, world } = renderApp('/project/1/cohorts')
  await user.click(await menuOf('Beta testers'))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete cohort' }))
  const dialog = await screen.findByRole('dialog', { name: 'Delete cohort?' })
  await within(dialog).findByText(/is gone from all lists/)
  await user.click(within(dialog).getByRole('button', { name: 'Delete cohort' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Beta testers' })).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('link', { name: 'Beta testers' })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/13/')).toEqual([{ deleted: true }, { deleted: false }])
})

test('adds a list of persons to a cohort that exists already', async () => {
  const { user, world } = renderApp('/project/1/persons')
  await user.click(await screen.findByRole('button', { name: 'Save as cohort' }))
  const dialog = await screen.findByRole('dialog', { name: 'Save as cohort' })
  await user.click(within(dialog).getByRole('radio', { name: 'A cohort that exists already' }))
  const add = within(dialog).getByRole('button', { name: 'Add to cohort' })
  expect(add).toHaveProperty('disabled', true)
  await user.click(within(dialog).getByRole('combobox', { name: 'Cohort' }))
  await user.click(await screen.findByRole('option', { name: 'Beta testers' }))
  expect(screen.queryByRole('option', { name: 'Trial users' })).toBeNull()
  await user.click(add)
  const done = await screen.findByRole('dialog', { name: 'Persons added' })
  expect(within(done).getByRole('link', { name: 'Open cohort' }).getAttribute('href')).toBe('/project/1/cohorts/13')
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/13/')).toEqual([{ query: expect.objectContaining({ kind: 'ActorsQuery' }) as unknown }])
})

test('filters the list by type', async () => {
  const { user } = renderApp('/project/1/cohorts')
  await screen.findByRole('link', { name: 'Trial users' })
  await user.click(screen.getByRole('combobox', { name: 'Type' }))
  await user.click(await screen.findByRole('option', { name: 'Static' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Trial users' })).toBeNull())
  expect(screen.getByRole('link', { name: 'Beta testers' })).toBeTruthy()
  expect(screen.getByRole('cell', { name: 'N/A' })).toBeTruthy()
})

test('makes a cohort by what people did', async () => {
  const { user, world } = renderApp('/project/1/cohorts/new')
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Buyers')
  const create = screen.getByRole('button', { name: 'Save' })
  expect(create).toHaveProperty('disabled', true)
  await user.click(screen.getByRole('combobox', { name: 'People who' }))
  await user.click(await screen.findByRole('option', { name: 'Did not complete an event multiple times' }))
  await user.click(screen.getByRole('combobox', { name: 'Event or action' }))
  await user.click(await screen.findByRole('option', { name: 'order placed' }))
  const times = screen.getByRole('spinbutton', { name: 'Number of times' })
  await user.clear(times)
  expect(screen.getByText('Say how many times.')).toBeTruthy()
  await user.type(times, '5')
  await user.click(create)
  expect(await screen.findByRole('heading', { level: 1, name: /Buyers/ })).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/cohorts/')).toEqual([
    {
      name: 'Buyers',
      description: '',
      filters: {
        properties: {
          type: 'OR',
          values: [
            {
              type: 'AND',
              values: [
                {
                  type: 'behavioral',
                  value: 'performed_event_multiple',
                  key: 'order placed',
                  event_type: 'events',
                  negation: true,
                  explicit_datetime: '-30d',
                  operator: 'gte',
                  operator_value: 5,
                },
              ],
            },
          ],
        },
      },
    },
  ])
})

test('uploads a list, and tells who was not found', async () => {
  const { user, world } = renderApp('/project/1/cohorts/new?type=static', withPersons)
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'List')
  expect(screen.getByRole('button', { name: 'Save' })).toHaveProperty('disabled', true)
  await user.upload(screen.getByLabelText('CSV file'), new File(['a\nb\n'], 'list.csv', { type: 'text/csv' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText(/1 of the 2 IDs in the last list/)).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/cohorts/')).toEqual([{ name: 'List', description: '', is_static: true, csv: 'a\nb\n' }])
})

test('makes a static cohort of chosen persons, or of who matches now', async () => {
  const { user, world } = renderApp('/project/1/cohorts/new?type=static', withPersons)
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Chosen')
  await user.click(await screen.findByRole('checkbox', { name: 'Choose ada@example.com' }))
  expect(within(screen.getByRole('region', { name: 'Selected people' })).getByText('ada@example.com')).toBeTruthy()
  await user.click(screen.getByRole('combobox', { name: 'Populate from' }))
  await user.click(await screen.findByRole('option', { name: 'Criteria · One-time snapshot' }))
  expect(await screen.findByRole('region', { name: 'Group A' })).toBeTruthy()
  // Criteria without an event cannot be saved.
  expect(screen.getByRole('button', { name: 'Save' })).toHaveProperty('disabled', true)
  await user.click(screen.getByRole('combobox', { name: 'Populate from' }))
  await user.click(await screen.findByRole('option', { name: 'Upload or add people' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByRole('heading', { level: 1, name: /Chosen/ })
  expect(sent(world, 'POST', '/api/projects/1/cohorts/')).toEqual([
    { name: 'Chosen', description: '', is_static: true, _create_static_person_ids: ['0195cccc-0000-7000-8000-000000000001'] },
  ])
})

test('the persons of a cohort can have other columns, but not be deleted there', async () => {
  const { user } = renderApp('/project/1/cohorts/12', withPersons)
  const table = await screen.findByRole('table', { name: 'Persons' })
  // A link that opens a card first.
  expect(await within(table).findByRole('button', { name: 'ada@example.com' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: /^(Delete|Remove) ada@example.com/ })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Configure columns' }))
  expect(await screen.findByRole('dialog', { name: /columns/i })).toBeTruthy()
})

test('asks before a person is removed from a static cohort', async () => {
  const { user, world } = renderApp('/project/1/cohorts/13', withPersons)
  await user.click(await screen.findByRole('button', { name: 'Remove ada@example.com from cohort' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'Remove person from cohort' })
  await user.click(within(dialog).getByRole('button', { name: 'Remove' }))
  await screen.findByText('Person removed from cohort')
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/13/remove_person_from_static_cohort/')).toEqual([
    { person_id: '0195cccc-0000-7000-8000-000000000001' },
  ])
})

test('adds persons by hand, but nobody twice', async () => {
  const { user, world } = renderApp('/project/1/cohorts/13', (made) => {
    withPersons(made)
    // The second one is not in the cohort.
    cohorts(made).members = cohorts(made).members.slice(0, 1)
  })
  await user.click(await screen.findByRole('button', { name: 'Add users' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Add users manually' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add users to cohort' })
  expect(await within(dialog).findByText('In cohort')).toBeTruthy()
  expect(within(dialog).queryByRole('checkbox', { name: 'Choose ada@example.com' })).toBeNull()
  await user.click(within(dialog).getByRole('checkbox', { name: 'Choose grace@example.com' }))
  await user.click(within(dialog).getByRole('button', { name: 'Cancel' }))
  await user.click(await screen.findByRole('button', { name: 'Keep selecting' }))
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  await screen.findByText('1 person added')
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/13/add_persons_to_static_cohort/')).toEqual([
    { person_ids: ['0195cccc-0000-7000-8000-000000000002'] },
  ])
})

test('shows stored criteria and sends only what was changed', async () => {
  const { user, world } = renderApp('/project/1/cohorts/12')
  const first = await screen.findByRole('region', { name: 'Group A' })
  expect(within(first).getByRole('spinbutton', { name: 'Number of times' })).toHaveProperty('value', '3')
  expect(within(first).getByRole('button', { name: /Period: Last 30 days/ })).toBeTruthy()
  expect(await within(first).findByText('Paying customers')).toBeTruthy()
  expect(await screen.findByText('Signed up')).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Filter out internal and test users' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('Cohort saved')
  const [body] = sent(world, 'PATCH', '/api/projects/1/cohorts/12/')
  expect(Object.keys(body ?? {})).toEqual(['filters'])
  expect(body?.filters).toMatchObject({ filterTestAccounts: true, properties: { type: 'OR' } })
})

test('duplicates and removes a group of criteria', async () => {
  const { user, world } = renderApp('/project/1/cohorts/11')
  await user.click(await screen.findByRole('button', { name: 'Duplicate group A' }))
  expect(await screen.findByRole('region', { name: 'Group B' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Remove group A' }))
  expect(screen.queryByRole('button', { name: 'Remove group A' })).toBeNull()
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/11/')).toEqual([])
})

test('shows a failed calculation, and criteria that it cannot edit', async () => {
  renderApp('/project/1/cohorts/11', (world) => {
    const [cohort] = cohorts(world).items
    if (!cohort) return
    cohort.last_error_message = 'The action 5 does not exist any more.'
    cohort.filters = { properties: { type: 'NOT', values: [] } }
  })
  expect(await screen.findByText(/The action 5 does not exist any more\./)).toBeTruthy()
  expect(screen.getByText(/can only be changed there/)).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy()
  expect(await screen.findByText('Used in 1 cohort')).toBeTruthy()
  expect(screen.getByRole('link', { name: 'Trial users', hidden: true })).toBeTruthy()
})

test('shows the last calculations, and a warning about them', async () => {
  const { user } = renderApp('/project/1/cohorts/11', (made) => {
    Object.assign(cohorts(made).items[0] ?? {}, { warning: 'The criteria name what was deleted: action 5.' })
  })
  expect(await screen.findByText(/action 5/)).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'History' }))
  const history = await screen.findByRole('table', { name: 'Last calculations' })
  expect(await within(history).findByText('It took too long.')).toBeTruthy()
})

test('a deleted cohort can be restored', async () => {
  const { user, world } = renderApp('/project/1/cohorts/13', (made) => {
    Object.assign(cohorts(made).items[2] ?? {}, { deleted: true })
  })
  await user.click(await screen.findByRole('button', { name: 'Restore' }))
  expect(await screen.findByRole('button', { name: 'Add users' })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/13/')).toEqual([{ deleted: false }])
})
