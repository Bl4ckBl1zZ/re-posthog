import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

const PATH = '/api/projects/1/annotations/'

test('writes a note in the time zone of the project, with an emoji', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  await user.click(await screen.findByRole('button', { name: 'New annotation' }))
  await user.type(await screen.findByLabelText('Content'), 'Price change')
  fireEvent.change(screen.getByLabelText('Date and time (Europe/Berlin)'), { target: { value: '2026-12-22T14:00' } })
  await user.click(screen.getByRole('button', { name: 'Choose an emoji' }))
  await user.click(await screen.findByRole('button', { name: '🚀' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('row', { name: /Price change 2026-12-22 14:00 Project/ })).toBeTruthy()
  expect(sent(world, 'POST', PATH)).toEqual([{ content: 'Price change', date_marker: '2026-12-22T13:00:00.000Z', scope: 'project', emoji: '🚀' }])
})

test('Ctrl and Enter saves a note', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  await user.click(await screen.findByRole('button', { name: 'New annotation' }))
  await user.type(await screen.findByLabelText('Content'), 'Short way{Control>}{Enter}{/Control}')
  await waitFor(() => expect(sent(world, 'POST', PATH)).toHaveLength(1))
  expect(await screen.findByRole('button', { name: 'Short way' })).toBeTruthy()
})

test('a note on one insight stays there, and its time keeps the seconds', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  const link = await screen.findByRole('link', { name: 'Sign-ups' })
  expect(link.getAttribute('href')).toBe('/project/1/insights/abc123')
  await user.click(screen.getByRole('button', { name: 'Edit New question in the form' }))
  const box = await screen.findByLabelText('Content')
  await user.clear(box)
  await user.type(box, 'Fewer questions')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('Fewer questions')).toBeTruthy()
  expect(sent(world, 'PATCH', `${PATH}3/`)).toEqual([{ content: 'Fewer questions', date_marker: '2026-12-10T09:30:15Z' }])
})

test('a link opens one note, and the address of PostHog leads there too', async () => {
  const { router } = renderApp('/project/1/data-management/annotations/2')
  const dialog = await screen.findByRole('dialog', { name: 'Edit annotation' })
  expect((within(dialog).getByLabelText('Content') as HTMLTextAreaElement).value).toBe('Winter sale')
  expect(router.state.location.pathname).toBe('/project/1/annotations')
  expect(router.state.location.search).toMatchObject({ note: 2 })
})

test('searches, and filters by scope', async () => {
  const { user, router } = renderApp('/project/1/annotations?scope=organization')
  expect(await screen.findByText('Winter sale')).toBeTruthy()
  expect(screen.queryByText('Version 2 released')).toBeNull()
  await user.type(screen.getByLabelText('Search annotations'), 'nothing')
  expect(await screen.findByText('Nothing found')).toBeTruthy()
  expect(router.state.location.search).toEqual({ q: 'nothing', scope: 'organization' })
})

test('the order is in the address', async () => {
  const { user, router } = renderApp('/project/1/annotations')
  await screen.findByText('Winter sale')
  await user.click(screen.getByRole('button', { name: /^Annotation/ }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sort: 'content', ascending: true }))
  const rows = screen.getAllByRole('row').slice(1).map((row) => row.textContent)
  expect(rows[0]).toContain('New question')
  expect(rows[2]).toContain('Winter sale')
})

test('deletes a note at once and brings it back, and says when that is refused', async () => {
  const { user, world } = renderApp('/project/1/annotations')
  await screen.findByRole('button', { name: 'Delete Winter sale' })
  world.intercept = ({ method }) => (method === 'DELETE' ? fail(403, 'permission_denied', 'Not allowed.') : undefined)
  await user.click(screen.getByRole('button', { name: 'Delete Winter sale' }))
  expect(await screen.findByText('Not allowed.')).toBeTruthy()
  world.intercept = null
  await user.click(screen.getByRole('button', { name: 'Delete Winter sale' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Winter sale' })).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('button', { name: 'Winter sale' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${PATH}2/`)).toEqual([{ deleted: false }])
})
