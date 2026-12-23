import { screen, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'

const PATH = (team: number) => `/project/${team}/data-management/ingestion-warnings`

test('explains each kind of warning', async () => {
  const { user, router } = renderApp(PATH(1))
  const merge = within(await screen.findByRole('article', { name: 'Merge refused: person is identified already' }))
  expect(merge.getByText('87 times')).toBeTruthy()
  expect(merge.getByText(/Call reset\(\) when someone signs out/)).toBeTruthy()
  const group = within(screen.getByRole('article', { name: 'Key of a group is too long' }))
  expect(group.getByText('Events dropped')).toBeTruthy()
  expect(group.queryByText('Open event')).toBeNull()
  expect(screen.getByRole('article', { name: 'something new' })).toBeTruthy()
  await user.click(merge.getByText('Last example'))
  await user.click(merge.getByText('Open event'))
  expect(await screen.findByRole('dialog', { name: 'order placed' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/activity/explore')
})

test('no warnings', async () => {
  renderApp(PATH(7))
  expect(await screen.findByText('No warnings')).toBeTruthy()
})

test('no access', async () => {
  renderApp(PATH(1), (world) => {
    world.intercept = ({ path }) => (path.includes('ingestion_warnings') ? fail(403, 'permission_denied', 'No access.') : undefined)
  })
  expect(await screen.findByText('No access.')).toBeTruthy()
})
