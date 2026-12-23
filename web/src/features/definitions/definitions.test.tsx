import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

test('describes an event', async () => {
  const { user, world } = renderApp('/project/1/data-management/events')
  await user.click(await screen.findByRole('button', { name: 'order placed' }))
  const panel = within(await screen.findByRole('dialog', { name: 'order placed' }))
  await user.type(panel.getByLabelText('Description'), 'After the payment')
  await user.type(panel.getByLabelText('Tags'), 'shop, money, shop,')
  await user.click(panel.getByRole('checkbox', { name: 'Verified' }))
  await user.click(panel.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('After the payment')).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/event_definitions/event-order%20placed/')).toEqual([
    { description: 'After the payment', tags: ['shop', 'money'], verified: true, hidden: false },
  ])
})

test('filters events, and keeps that in the address', async () => {
  const { user, router } = renderApp('/project/1/data-management/events?only=event_custom')
  expect(await screen.findByRole('button', { name: 'order placed' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: '$pageview' })).toBeNull()
  await user.type(screen.getByLabelText('Search events'), 'cart')
  await waitFor(() => expect(screen.queryByRole('button', { name: 'order placed' })).toBeNull())
  expect(screen.getByRole('button', { name: 'added to cart' })).toBeTruthy()
  expect(router.state.location.search).toEqual({ q: 'cart', only: 'event_custom' })
})

test('sets how the values of a property are read', async () => {
  const { user, world } = renderApp('/project/1/data-management/properties?of=person')
  await user.click(await screen.findByRole('button', { name: 'plan' }))
  await user.click(await screen.findByLabelText('Kind of value'))
  await user.click(await screen.findByRole('option', { name: 'Not known' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('row', { name: /plan Not known/ })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/property_definitions/person-plan/')[0]).toMatchObject({ property_type: null })
})

test('properties of a group type, whose number is in the address', async () => {
  const { world } = renderApp('/project/1/data-management/properties?of=0')
  expect(await screen.findByRole('button', { name: 'industry' })).toBeTruthy()
  expect(world.requests.some(({ query }) => query.includes('type=group') && query.includes('group_type_index=0'))).toBe(true)
})

test('deletes a definition, and says when that is refused', async () => {
  const { user, world } = renderApp('/project/1/data-management/events')
  await user.click(await screen.findByRole('button', { name: 'order placed' }))
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  world.intercept = ({ method }) => (method === 'DELETE' ? fail(403, 'permission_denied', 'Not allowed.') : undefined)
  await user.click(dialog.getByRole('button', { name: 'Delete definition' }))
  expect(await dialog.findByText('Not allowed.')).toBeTruthy()
  world.intercept = null
  await user.click(dialog.getByRole('button', { name: 'Delete definition' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'order placed' })).toBeNull())
})
