import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { actions } from './mock'

/** The menu at the end of the row of an action. */
const menuOf = async (name: string) => within((await screen.findByRole('link', { name })).closest('tr') as HTMLElement).getByRole('button', { name: 'More' })

test('lists, filters and pins actions', async () => {
  const { user, world } = renderApp('/project/1/actions')
  expect(await screen.findByRole('link', { name: 'Checkout started' })).toBeTruthy()
  expect(screen.getByText(/URL contains "\/checkout"/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Pin Signed up' }))
  expect(await screen.findByRole('button', { name: 'Unpin Signed up' })).toBeTruthy()
  expect(typeof sent(world, 'PATCH', '/api/projects/1/actions/32/')[0]?.pinned_at).toBe('string')

  await user.click(screen.getByRole('button', { name: 'Created by: Any user' }))
  await user.click(await screen.findByRole('checkbox', { name: 'Alex Sample' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Checkout started' })).toBeNull())
  expect(screen.getByRole('link', { name: 'Signed up' })).toBeTruthy()
  await user.keyboard('{Escape}')
  await user.click(screen.getByRole('button', { name: 'Clear created by' }))
  expect(await screen.findByRole('link', { name: 'Checkout started' })).toBeTruthy()

  await user.type(screen.getByRole('searchbox', { name: 'Search for actions' }), 'zzz')
  expect(await screen.findByText('No results')).toBeTruthy()
})

test('deletes at once what nothing uses, and brings it back', async () => {
  const { user, world } = renderApp('/project/1/actions')
  await user.click(await menuOf('Signed up'))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete action' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Signed up' })).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('link', { name: 'Signed up' })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/actions/32/')).toEqual([{ deleted: true }, { deleted: false }])
})

test('says what uses an action before it is deleted', async () => {
  const { user, world } = renderApp('/project/1/actions')
  await user.click(await menuOf('Checkout started'))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete action' }))
  const dialog = await screen.findByRole('alertdialog', { name: 'This action is used by other resources' })
  expect(within(dialog).getByText(/is referenced by 2 resources/)).toBeTruthy()
  expect(within(dialog).getByText(/Checkout funnel/)).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/actions/31/')).toEqual([])
  await user.click(within(dialog).getByRole('button', { name: 'Delete anyway' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Checkout started' })).toBeNull())
})

test('makes an action from clicks', async () => {
  const { user, world } = renderApp('/project/1/actions/new')
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Signed up')
  await user.click(screen.getByRole('radio', { name: 'Autocapture' }))
  await user.type(await screen.findByRole('searchbox', { name: 'Element text' }), 'Buy')
  await user.click(within(screen.getByRole('radiogroup', { name: 'Element text: how to compare' })).getByRole('radio', { name: 'contains' }))
  await user.type(screen.getByRole('searchbox', { name: 'Element matches HTML selector' }), 'a.buy')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('This project already has an action with this name.')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: /^Signed up/ }))
  await user.type(screen.getByRole('textbox', { name: 'Name' }), ' 2')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { level: 1, name: /Signed up 2/ })).toBeTruthy()
  expect(actions(world).items.at(-1)?.steps).toEqual([{ event: '$autocapture', text: 'Buy', text_matching: 'contains', selector: 'a.buy' }])
})

test('a new action needs a name', async () => {
  const { user, world } = renderApp('/project/1/actions/new')
  await screen.findByRole('textbox', { name: 'Name' })
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('Enter a name for the action.')).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/actions/')).toEqual([])
})

test('a copy is only a form until it is saved', async () => {
  const { user, world } = renderApp('/project/1/actions/new?from=32')
  expect(await screen.findByRole('textbox', { name: 'Name' })).toHaveProperty('value', 'Signed up (copy)')
  expect(actions(world).items).toHaveLength(2)
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { level: 1, name: /Signed up \(copy\)/ })).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/actions/')).toEqual([
    { name: 'Signed up (copy)', description: '', steps: [{ event: 'signed up' }], tags: ['growth'] },
  ])
})

test('sends only what was changed', async () => {
  const { user, world } = renderApp('/project/1/actions/31')
  expect(await screen.findByRole('button', { name: 'No changes' })).toHaveProperty('disabled', true)
  await user.click(screen.getByRole('button', { name: 'Remove match group 2' }))
  // The last one cannot be taken away.
  expect(screen.queryByRole('button', { name: 'Remove match group 1' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('Action saved')
  expect(sent(world, 'PATCH', '/api/projects/1/actions/31/')).toEqual([{ steps: [{ event: '$pageview', url: '/checkout', url_matching: 'contains' }] }])
})

test('the name is edited in its place, and saved with the rest', async () => {
  const { user, world } = renderApp('/project/1/actions/32')
  await user.click(await screen.findByRole('button', { name: /^Signed up/ }))
  const name = screen.getByRole('textbox', { name: 'Name' })
  await user.clear(name)
  await user.type(name, 'Registered{Enter}')
  await user.click(await screen.findByRole('button', { name: 'Save' }))
  await screen.findByText('Action saved')
  expect(sent(world, 'PATCH', '/api/projects/1/actions/32/')).toEqual([{ name: 'Registered' }])
})

test('shows what uses the action', async () => {
  renderApp('/project/1/actions/31')
  const insights = await screen.findByRole('table', { name: 'Used in analytics' })
  expect(await within(insights).findByRole('link', { name: 'Checkout funnel' })).toBeTruthy()
  const destinations = screen.getByRole('table', { name: 'Connected destinations' })
  expect(within(destinations).getByRole('link', { name: 'Checkout to Slack' })).toBeTruthy()
  expect(screen.getByRole('link', { name: 'New destination' }).getAttribute('href')).toBe('/project/1/destinations/new?action=31')
})

test('an action that is not there', async () => {
  renderApp('/project/1/actions/99')
  expect(await screen.findByText('Not found.')).toBeTruthy()
})

test('a deleted action can be restored', async () => {
  const { user, world } = renderApp('/project/1/actions/32', (made) => {
    const action = actions(made).items.find(({ id }) => id === 32)
    if (action) action.deleted = true
  })
  await user.click(await screen.findByRole('button', { name: 'Restore' }))
  expect(await screen.findByRole('button', { name: 'No changes' })).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/actions/32/')).toEqual([{ deleted: false }])
})

test('shows matching events before the action is saved', async () => {
  const { user, world } = renderApp('/project/1/actions/32')
  await user.click(await screen.findByRole('button', { name: 'Add match group' }))
  expect(await screen.findByText(/1,204 events of the last 24 hours match/, undefined, { timeout: 3000 })).toBeTruthy()
  expect(within(screen.getByRole('table', { name: 'Matching events' })).getByText(/Buy now/)).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/actions/preview/')).toEqual([
    { steps: [{ event: 'signed up' }, { event: '$pageview' }], hours: 24, limit: 50 },
  ])
})
