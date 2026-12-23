import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import { replay } from './mock'
import { toBody, toValues } from './settings'

const base = '/project/1/replay'

test('filters go to the server and into the address', async () => {
  const { user, world, router } = renderApp(base)
  const table = await screen.findByRole('table', { name: 'Recordings' })
  await within(table).findByText('visitor-1001')
  await user.click(screen.getByRole('button', { name: 'Filters' }))
  await user.type(screen.getByLabelText('At least (seconds)'), '90')
  await user.click(screen.getByRole('checkbox', { name: 'With console errors' }))
  await user.click(screen.getByRole('button', { name: 'Apply filters' }))
  await waitFor(() => expect(within(table).queryByText('visitor-1001')).toBeNull())
  expect(router.state.location.search).toMatchObject({ min: 90, errors: true })
  const last = world.requests.findLast(({ path }) => path.endsWith('/session_recordings'))
  const query = new URLSearchParams(last?.query)
  expect(query.get('duration_min')).toBe('90')
  expect(query.get('console_errors_min')).toBe('1')
  expect(query.get('date_from')).toMatch(/^\d{4}-.*Z$/)
})

test('sorts on the server and loads more', async () => {
  const { user, world } = renderApp(`${base}?from=all`)
  await screen.findByText('visitor-1001')
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  await screen.findByText('visitor-1026')
  await user.click(screen.getByRole('button', { name: /Clicks/ }))
  await waitFor(() => expect(world.requests.at(-1)?.query).toContain('order=click_count'))
  expect(world.requests.at(-1)?.query).toContain('date_from=all')
})

test('deletes what is selected, after asking', async () => {
  const { user, world } = renderApp(base)
  await user.click(await screen.findByLabelText('Select the recording of visitor-1001'))
  await user.click(screen.getByLabelText('Select the recording of visitor-1002'))
  await user.click(screen.getByRole('button', { name: 'Delete 2 selected' }))
  await user.click(await screen.findByRole('button', { name: 'Delete 2 recordings' }))
  await waitFor(() => expect(screen.queryByText('visitor-1001')).toBeNull())
  expect(replay(world).recordings).toHaveLength(58)
})

test('saves filters as a playlist and opens them again', async () => {
  const { user, router } = renderApp(`${base}?errors=true`)
  await user.click(await screen.findByRole('button', { name: 'Save filters' }))
  await user.type(await screen.findByLabelText('Name'), 'With errors')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('With errors is in the playlists')
  await user.click(screen.getByRole('link', { name: 'Playlists' }))
  await user.click(await screen.findByRole('link', { name: 'With errors' }))
  await user.click(await screen.findByRole('link', { name: 'Show what fits the filters' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ errors: true }))
})

test('a playlist can lose a recording and be deleted', async () => {
  const { user, world, router } = renderApp(`${base}/playlists/pl-errors`)
  await user.click(await screen.findByRole('button', { name: 'Remove the recording of visitor-1004' }))
  await waitFor(() => expect(replay(world).items.get('pl-errors')).toEqual(['session-0']))
  await user.click(screen.getByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete playlist' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(`${base}/playlists`))
  await screen.findByText('No playlists yet')
})

test('a recording is shared with a link, and with another one', async () => {
  const { user, world } = renderApp(`${base}/session-0`)
  await user.click(await screen.findByRole('button', { name: 'Share' }))
  await user.click(await screen.findByRole('switch', { name: 'Share with a link' }))
  await screen.findByText(/\/shared\/link-session-0$/)
  // As after a move from PostHog.
  const sharing = replay(world).sharing
  expect(sharing.get('session-0')).toMatchObject({ enabled: true })
  await user.click(screen.getByRole('button', { name: 'Make a new link' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Make a new link' }))
  await screen.findByText(/\/shared\/link-session-0-new$/)
  await user.click(screen.getByRole('switch', { name: 'Share with a link' }))
  await waitFor(() => expect(sharing.get('session-0')).toMatchObject({ enabled: false }))
  expect(screen.queryByText(/\/shared\//)).toBeNull()
})

const link = { enabled: true, access_token: 'abc', created_at: null, password_required: false }

test('a shared recording opens without an account and asks for nothing else', async () => {
  const { user, world } = renderApp('/shared/abc', (prepared) => {
    prepared.signedIn = false
    replay(prepared).sharing.set('session-0', link)
  })
  expect(await screen.findByRole('heading', { name: 'Session recording' })).toBeTruthy()
  await user.click(await screen.findByRole('tab', { name: /Network/ }))
  expect(screen.queryByText(/anna0/)).toBeNull()
  expect(screen.queryByRole('tab', { name: 'Person' })).toBeNull()
  for (const { path } of world.requests) expect(path).toMatch(/^\/api\/(shared\/abc\/|shared_recordings\/abc)/)
})

test('a shared recording with a password asks for it', async () => {
  const { user } = renderApp('/shared/abc', (prepared) => {
    prepared.signedIn = false
    replay(prepared).sharing.set('session-0', { ...link, password_required: true })
    replay(prepared).locked.add('abc')
  })
  await user.type(await screen.findByLabelText('Password'), 'wrong')
  await user.click(screen.getByRole('button', { name: 'Open' }))
  await screen.findByText('This password is not right.')
  await user.clear(screen.getByLabelText('Password'))
  await user.type(screen.getByLabelText('Password'), 'open sesame')
  await user.click(screen.getByRole('button', { name: 'Open' }))
  expect(await screen.findByRole('heading', { name: 'Session recording' })).toBeTruthy()
  sessionStorage.clear()
})

test('a fault of the server is shown', async () => {
  renderApp(base, (world) => {
    world.intercept = ({ path }) =>
      path.endsWith('/session_recordings') ? Response.json({ detail: 'No access.' }, { status: 403 }) : undefined
  })
  expect(await screen.findByText('No access.')).toBeTruthy()
})

test('settings send only what was changed, and keep what they do not know', async () => {
  const { user, world } = renderApp(`${base}/settings`)
  await user.click(await screen.findByRole('switch', { name: 'Record sessions' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('Recording settings saved')
  expect(world.requests.findLast(({ method }) => method === 'PATCH')?.body).toEqual({ session_recording_opt_in: true })

  const saved = {
    session_recording_opt_in: true,
    replay_retention_days: 90,
    settings: {
      session_recording_sample_rate: '0.25',
      session_recording_masking_config: { maskAllInputs: false, maskTextSelector: '.a', blockSelector: '.b' },
    },
  }
  expect(toValues(saved)).toMatchObject({ enabled: true, retention: '90', sample: '25', maskInputs: false, maskText: '.a' })
  expect(toBody({ sample: '100', minimum: '2.5', maskText: '', domains: ' https://a.example \n\n' }, saved)).toEqual({
    settings: {
      session_recording_sample_rate: null,
      session_recording_minimum_duration_milliseconds: 2500,
      session_recording_masking_config: { maskAllInputs: false, blockSelector: '.b' },
      recording_domains: ['https://a.example'],
    },
  })
  const replayConfig = { record_canvas: false, other: 1 }
  expect(toBody({ canvas: true }, { settings: { session_replay_config: replayConfig } })).toEqual({
    settings: { session_replay_config: { record_canvas: true, other: 1 } },
  })
})
