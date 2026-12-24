import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'

const PATH = (team: number) => `/project/${team}/data-management/ingestion-warnings`

test('lists the warnings, and explains one', async () => {
  const { user, router } = renderApp(PATH(1))
  const row = await screen.findByRole('row', { name: /Merge refused: person is identified already.*87/ })
  expect(screen.getByRole('row', { name: /Key of a group is too long.*Events dropped/ })).toBeTruthy()
  expect(screen.getByRole('row', { name: /something new/ })).toBeTruthy()
  // The button that opens the row is the first in it.
  await user.click(within(row).getAllByRole('button')[0]!)
  expect(await screen.findByText(/Call reset\(\) when someone signs out/)).toBeTruthy()
  await user.click(screen.getByText('Open event'))
  expect(await screen.findByRole('dialog', { name: /order placed/i })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/activity/explore')
})

test('finds a warning by an id in its example', async () => {
  const { user } = renderApp(PATH(1))
  await user.type(await screen.findByLabelText('Search warnings'), '000000000999')
  await waitFor(() => expect(screen.queryByRole('row', { name: /Merge refused/ })).toBeNull())
  expect(screen.getByRole('row', { name: /Key of a group is too long/ })).toBeTruthy()
})

test('no warnings', async () => {
  renderApp(PATH(7))
  expect(await screen.findByText('Nice! No ingestion warnings in the past 30 days')).toBeTruthy()
  expect(screen.getByRole('link', { name: 'Explore your events' })).toBeTruthy()
})

test('no access', async () => {
  renderApp(PATH(1), (world) => {
    world.intercept = ({ path }) => (path.includes('ingestion_warnings') ? fail(403, 'permission_denied', 'No access.') : undefined)
  })
  expect(await screen.findByText('No access.')).toBeTruthy()
})
