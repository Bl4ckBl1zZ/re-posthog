import { screen, waitFor } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import { parseLiveEvent } from './api'

test('counts what arrives and stops when paused', async () => {
  const { user } = renderApp('/project/1/activity/live')
  await waitFor(() => expect(screen.getByText(/events since/).textContent).toMatch(/^4\d events/), { timeout: 3000 })
  await user.click(screen.getByRole('button', { name: 'Pause' }))
  expect(await screen.findByText('Paused')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Clear' }))
  expect(screen.getByText(/events since/).textContent).toMatch(/^0 events/)
})

test('skips messages that are no events', () => {
  for (const data of ['', 'null', '{}', '[1]', '{"uuid":1}']) expect(parseLiveEvent(data)).toBeNull()
  expect(parseLiveEvent('{"uuid":"a","event":"b"}')).toMatchObject({ uuid: 'a', event: 'b', properties: {} })
})
