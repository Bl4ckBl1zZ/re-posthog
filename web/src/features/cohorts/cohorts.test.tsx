import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { cohorts } from './mock'

test('lists cohorts, and says why one cannot be deleted', async () => {
  const { user } = renderApp('/project/1/cohorts')
  expect(await screen.findByRole('link', { name: 'Trial users' })).toBeTruthy()
  expect(screen.getByRole('cell', { name: '1,204' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'More for Paying customers' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  const dialog = await screen.findByRole('alertdialog')
  await user.click(within(dialog).getByRole('button', { name: 'Delete cohort' }))
  expect(await within(dialog).findByText("The cohort is used by cohorts 'Trial users'.")).toBeTruthy()
})

test('makes a cohort by what people did', async () => {
  const { user, world } = renderApp('/project/1/cohorts/new')
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Buyers')
  const create = screen.getByRole('button', { name: 'Create cohort' })
  expect(create).toHaveProperty('disabled', true)
  await user.click(screen.getByRole('combobox', { name: 'People who' }))
  await user.click(await screen.findByRole('option', { name: 'did not do that many times' }))
  await user.click(screen.getByRole('combobox', { name: 'Event or action' }))
  await user.click(await screen.findByRole('option', { name: 'order placed' }))
  const times = screen.getByRole('spinbutton', { name: 'Number of times' })
  await user.clear(times)
  expect(screen.getByText('Say how many times.')).toBeTruthy()
  await user.type(times, '5')
  await user.click(create)
  expect(await screen.findByRole('heading', { level: 1, name: 'Buyers' })).toBeTruthy()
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

test('uploads a list and tells who was not found', async () => {
  const { user, world } = renderApp('/project/1/cohorts/new?type=static')
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'List')
  await user.upload(screen.getByLabelText('CSV file'), new File(['a\nb\n'], 'list.csv', { type: 'text/csv' }))
  await user.click(screen.getByRole('button', { name: 'Create cohort' }))
  expect(await screen.findByText(/1 of the 2 IDs in the last list/)).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/cohorts/')).toEqual([
    { name: 'List', description: '', is_static: true, csv: 'a\nb\n' },
  ])
  await user.click(screen.getByRole('button', { name: 'Remove ada@example.com' }))
  await waitFor(() => expect(screen.queryByText('ada@example.com')).toBeNull())
})

test('shows stored criteria and sends only what was changed', async () => {
  const { user, world } = renderApp('/project/1/cohorts/12')
  const first = await screen.findByRole('region', { name: 'Group 1' })
  expect(within(first).getByRole('spinbutton', { name: 'Number of times' })).toHaveProperty('value', '3')
  expect(within(first).getByRole('button', { name: /Period: Last 30 days/ })).toBeTruthy()
  expect(await within(first).findByText('Paying customers')).toBeTruthy()
  expect(await screen.findByText('Signed up')).toBeTruthy()
  const name = screen.getByRole('textbox', { name: 'Name' })
  await user.type(name, '!')
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Cohort saved')
  expect(sent(world, 'PATCH', '/api/projects/1/cohorts/12/')).toEqual([{ name: 'Trial users!' }])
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
  expect(await screen.findByText('Trial users')).toBeTruthy()
})

test('shows the last calculations, and a warning about them', async () => {
  renderApp('/project/1/cohorts/11', (made) => {
    Object.assign(cohorts(made).items[0] ?? {}, { warning: 'The criteria name what was deleted: action 5.' })
  })
  expect(await screen.findByText(/action 5/)).toBeTruthy()
  const history = await screen.findByRole('table', { name: 'Last calculations' })
  expect(await within(history).findByText('It took too long.')).toBeTruthy()
})
