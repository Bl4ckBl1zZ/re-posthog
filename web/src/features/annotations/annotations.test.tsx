import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

const PATH = '/api/projects/1/annotations/'

test('writes a note in the time zone of the project', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  await user.click(await screen.findByRole('button', { name: 'New annotation' }))
  await user.type(await screen.findByLabelText('Text'), 'Price change')
  fireEvent.change(screen.getByLabelText('Time (Europe/Berlin)'), { target: { value: '2026-12-22T14:00' } })
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('row', { name: /Price change 2026-12-22 14:00 This project/ })).toBeTruthy()
  expect(sent(world, 'POST', PATH)).toEqual([
    { content: 'Price change', date_marker: '2026-12-22T13:00:00.000Z', scope: 'project' },
  ])
})

test('a note on one insight stays there, and its time keeps the seconds', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  const link = await screen.findByRole('link', { name: 'Sign-ups' })
  expect(link.getAttribute('href')).toBe('/project/1/insights/abc123')
  await user.click(screen.getByRole('button', { name: 'Change New question in the form' }))
  const box = await screen.findByLabelText('Text')
  await user.clear(box)
  await user.type(box, 'Fewer questions')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('Fewer questions')).toBeTruthy()
  expect(sent(world, 'PATCH', `${PATH}3/`)).toEqual([{ content: 'Fewer questions', date_marker: '2026-12-10T09:30:15Z' }])
})

test('searches, and filters by place', async () => {
  const { user, router } = renderApp('/project/1/annotations?scope=organization')
  expect(await screen.findByText('Winter sale')).toBeTruthy()
  expect(screen.queryByText('Version 2 released')).toBeNull()
  await user.type(screen.getByLabelText('Search annotations'), 'nothing')
  expect(await screen.findByText('Nothing found')).toBeTruthy()
  expect(router.state.location.search).toEqual({ q: 'nothing', scope: 'organization' })
})

test('deletes a note, and says when that is refused', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  await user.click(await screen.findByRole('button', { name: 'Delete Winter sale' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  world.intercept = ({ method }) => (method === 'DELETE' ? fail(403, 'permission_denied', 'Not allowed.') : undefined)
  await user.click(dialog.getByRole('button', { name: 'Delete annotation' }))
  expect(await dialog.findByText('Not allowed.')).toBeTruthy()
  world.intercept = null
  await user.click(dialog.getByRole('button', { name: 'Delete annotation' }))
  await waitFor(() => expect(screen.queryByText('Winter sale')).toBeNull())
})
