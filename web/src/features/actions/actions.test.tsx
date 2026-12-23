import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { actions } from './mock'

test('lists, finds, pins and deletes actions', async () => {
  const { user, world } = renderApp('/project/1/actions')
  expect(await screen.findByRole('link', { name: 'Checkout started' })).toBeTruthy()
  expect(screen.getByText(/any event|\$pageview, URL contains "\/checkout"/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Pin Signed up' }))
  expect(await screen.findByText('Pinned')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'More for Signed up' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete action' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Signed up' })).toBeNull())
  expect(sent(world, 'PATCH', '/api/projects/1/actions/32/').at(-1)).toEqual({ deleted: true })
  await user.type(screen.getByRole('searchbox', { name: 'Search actions' }), 'zzz')
  expect(await screen.findByText('Nothing found')).toBeTruthy()
})

test('makes an action from clicks', async () => {
  const { user, world } = renderApp('/project/1/actions/new')
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Signed up')
  await user.click(screen.getByRole('combobox', { name: 'Event' }))
  await user.click(await screen.findByRole('option', { name: '$autocapture' }))
  await user.type(await screen.findByRole('textbox', { name: 'Text of the element' }), 'Buy')
  await user.type(screen.getByRole('textbox', { name: /CSS selector/ }), 'a.buy')
  await user.click(screen.getByRole('button', { name: 'Create action' }))
  expect(await screen.findByText('This project already has an action with this name.')).toBeTruthy()
  await user.type(screen.getByRole('textbox', { name: 'Name' }), ' 2')
  await user.click(screen.getByRole('button', { name: 'Create action' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Signed up 2' })).toBeTruthy()
  expect(actions(world).items.at(-1)?.steps).toEqual([
    { event: '$autocapture', text: 'Buy', text_matching: 'exact', selector: 'a.buy' },
  ])
})

test('sends only what was changed', async () => {
  const { user, world } = renderApp('/project/1/actions/31')
  const name = await screen.findByRole('textbox', { name: 'Name' })
  await user.click(screen.getByRole('button', { name: 'Remove match group 2' }))
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Action saved')
  expect(sent(world, 'PATCH', '/api/projects/1/actions/31/')).toEqual([
    { steps: [{ event: '$pageview', url: '/checkout', url_matching: 'contains' }] },
  ])
  expect((name as HTMLInputElement).value).toBe('Checkout started')
})

test('pins from the page of an action', async () => {
  const { user, world } = renderApp('/project/1/actions/32')
  await user.click(await screen.findByRole('button', { name: 'Pin' }))
  await user.click(await screen.findByRole('button', { name: 'Unpin' }))
  expect(await screen.findByRole('button', { name: 'Pin' })).toBeTruthy()
  const [pin, unpin] = sent(world, 'PATCH', '/api/projects/1/actions/32/')
  expect(typeof pin?.pinned_at).toBe('string')
  expect(unpin).toEqual({ pinned_at: null })
})

test('an action that is not there', async () => {
  renderApp('/project/1/actions/99')
  expect(await screen.findByText('Not found.')).toBeTruthy()
})

test('shows matching events before the action is saved', async () => {
  const { user, world } = renderApp('/project/1/actions/32')
  await user.click(await screen.findByRole('button', { name: 'Show events' }))
  expect(await screen.findByText(/1,204 events match/)).toBeTruthy()
  expect(within(screen.getByRole('table', { name: 'Matching events' })).getByText('user-1')).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/actions/preview/')).toEqual([{ steps: [{ event: 'signed up' }] }])
})
