import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import type { World } from '@/testing/world'

import { instance } from './mock'
import { formatBytes, formatSeconds } from './values'

const asAdmin = (world: World) => {
  world.instanceAdmin = true
}

test('shows the state and runs a failed job again', async () => {
  const { user, world } = renderApp('/project/1/instance', asAdmin)
  expect(await screen.findByText('26.8.72.6, 12.5 GB')).toBeTruthy()
  expect(screen.getByText('210 GB free of 400 GB')).toBeTruthy()
  expect(within(screen.getByRole('navigation', { name: 'Main' })).getByRole('link', { name: 'Instance' })).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Internal metrics' }))
  await user.click(await screen.findByRole('button', { name: 'Run alerts.send 41 now' }))
  await waitFor(() => expect(instance(world).jobs[0]?.state).toBe('ready'))
  expect(await screen.findByText('There are no such jobs.')).toBeTruthy()
})

test('brings a deleted project back while its data is there', async () => {
  const { user, world } = renderApp('/project/1/instance?tab=deletions', asAdmin)
  const table = within(await screen.findByRole('table', { name: 'Deleted projects and organisations' }))
  await user.click(await table.findByRole('button', { name: 'Bring back Old shop' }))
  expect(await screen.findByText('Old shop is back')).toBeTruthy()
  expect(instance(world).deletions[0]?.state).toBe('cancelled')
  expect(await table.findByText('Stays')).toBeTruthy()
  // The other one is gone for good.
  expect(table.queryByRole('button', { name: /Bring back/ })).toBeNull()
})

test('says what needs a look', async () => {
  renderApp('/project/1/instance', (world) => {
    asAdmin(world)
    const { status } = instance(world)
    status.clickhouse = { version: null, size_bytes: null }
    status.ingestion.ingest.seconds = 7200
    status.ingestion.inserts_without_sessions = 12
    status.unreadable = { files: 1, bytes: 2048, since: '2026-12-01T12:00:00Z', deleted_at: '2026-12-31T12:00:00Z' }
    status.places = { is_built_in: false, warning: 'new events get no country and no city' }
    status.disks = [{ name: 'data', free_bytes: 1024 ** 3, total_bytes: 400 * 1024 ** 3 }]
  })
  expect(await screen.findByText('ClickHouse does not answer.')).toBeTruthy()
  expect(screen.getByText('Events are stored 2.0 h late.')).toBeTruthy()
  expect(screen.getByText(/the last 12 times, ClickHouse could not write them/)).toBeTruthy()
  expect(screen.getByText('New events get no country and no city.')).toBeTruthy()
  expect(screen.getByText(/cannot be read: 1 file, 2.0 KB, since 1 Dec 2026. They are deleted from 31 Dec 2026 on/)).toBeTruthy()
  expect(screen.getByText('The disk of the server has only 1.0 GB left.')).toBeTruthy()
})

test('is not for everyone', async () => {
  const { world } = renderApp('/project/1/instance')
  expect(await screen.findByText(/Only administrators of the whole installation/)).toBeTruthy()
  expect(screen.queryByRole('link', { name: 'Instance' })).toBeNull()
  expect(world.requests.some(({ path }) => path.startsWith('/api/instance'))).toBe(false)
})

test('sizes and times', () => {
  expect([0, 1023, 1536, 250 * 1024 ** 2].map(formatBytes)).toEqual(['0 bytes', '1,023 bytes', '1.5 KB', '250 MB'])
  expect([4, 90, 7200, 864_000].map(formatSeconds)).toEqual(['4 s', '2 min', '2.0 h', '10 days'])
})
