import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import { replay } from './mock'
import { savedFilterOf } from './saved'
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

test('properties, cohorts and internal users are filters', async () => {
  const { user, world, router } = renderApp(base)
  await user.click(await screen.findByRole('button', { name: 'Filters' }))
  await user.click(screen.getByRole('button', { name: 'Add a property or cohort' }))
  await user.click(await screen.findByRole('option', { name: '$session_duration' }))
  await user.type(screen.getByLabelText('Value'), '60')
  await user.click(screen.getByRole('button', { name: 'Add a property or cohort' }))
  await user.click(await screen.findByRole('option', { name: 'Paying customers' }))
  // Without a value it does not count.
  await user.click(screen.getByRole('button', { name: 'Add a property or cohort' }))
  await user.click(await screen.findByRole('option', { name: '$browser' }))
  await user.click(screen.getByRole('checkbox', { name: 'Leave out internal and test users' }))
  await user.click(screen.getByRole('button', { name: 'Apply filters' }))
  await screen.findByRole('button', { name: 'Filters (3)' })
  const query = () => new URLSearchParams(world.requests.findLast(({ path }) => path.endsWith('/session_recordings'))?.query)
  await waitFor(() => expect(query().get('filter_test_accounts')).toBe('true'))
  expect(JSON.parse(query().get('properties') ?? '')).toMatchObject([
    { type: 'session', key: '$session_duration', operator: 'gt', value: 60 },
    { type: 'cohort', value: 11 },
  ])
  expect(router.state.location.search).toMatchObject({ withoutTests: true })
  await user.click(screen.getByRole('button', { name: 'Clear filters' }))
  await screen.findByRole('button', { name: 'Filters' })
  expect(router.state.location.search).not.toHaveProperty('properties')
})

test('a saved filter of PostHog opens, and says what it leaves out', async () => {
  const { user, router } = renderApp(`${base}/playlists/pl-posthog`)
  await screen.findByText('$browser is Chrome or $browser is Safari')
  await screen.findByText('recording snapshot_source')
  await user.click(await screen.findByRole('link', { name: 'Show the recordings' }))
  await waitFor(() =>
    expect(router.state.location.search).toMatchObject({
      from: '-14d',
      active: true,
      min: 25.001,
      withoutTests: true,
      properties: [
        { type: 'person', key: 'plan', operator: 'exact', value: ['pro'] },
        { type: 'hogql', key: 'matchesAction(4)' },
      ],
    }),
  )
})

test('saved filters of old and new kinds', () => {
  const read = (filters: Record<string, unknown>, recording_count = 0) => savedFilterOf({ filters, recording_count })
  expect(read({})).toBeNull()
  expect(read({ search: { errors: true } })).toMatchObject({ search: { errors: true }, missing: [] })
  // The usual filters say nothing about a collection.
  const usual = { date_from: '-3d', duration: [{ key: 'active_seconds', operator: 'gt', value: 5 }], filter_group: { type: 'AND', values: [{ type: 'AND', values: [] }] } }
  expect(read(usual, 3)).toBeNull()
  expect(read(usual)).toMatchObject({ search: { min: 5.001, active: true }, missing: [] })
  const old = read({
    date_from: '-21d',
    events: [{ id: 'paid', name: 'paid', properties: [] }, { id: '$pageview', properties: [{ key: 'a' }] }],
    actions: [{ id: '7', name: 'Bought' }],
    properties: [{ key: 'email', type: 'person', operator: 'icontains', value: '@example.com' }],
    session_recording_duration: { type: 'recording', key: 'duration', operator: 'gt', value: 60 },
    duration_type_filter: 'duration',
    console_logs: ['error'],
    console_search_query: 'oops',
  })
  expect(old).toMatchObject({
    search: { from: '-21d', events: ['paid'], errors: true, console: 'oops', min: 60.001, active: false },
    missing: ['event $pageview with its own filters'],
  })
  expect(old?.search.properties).toMatchObject([{ key: 'matchesAction(7)' }, { key: 'email', type: 'person' }])
  const visited = { type: 'recording', key: 'visited_page', operator: 'icontains', value: '/pay' }
  expect(read({ filter_group: visited, person_uuid: 'u', session_ids: ['a'] })).toMatchObject({
    search: { person: 'u', properties: [{ type: 'event', key: '$current_url', operator: 'icontains', value: '/pay' }] },
    missing: ['session_ids'],
  })
})

test('a playlist can lose a recording and be deleted', async () => {
  const { user, world, router } = renderApp(`${base}/playlists/pl-errors`)
  await user.click(await screen.findByRole('button', { name: 'Remove the recording of visitor-1004' }))
  await waitFor(() => expect(replay(world).items.get('pl-errors')).toEqual(['session-0']))
  await user.click(screen.getByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete playlist' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(`${base}/playlists`))
  await waitFor(() => expect(screen.queryByText('Broken checkouts')).toBeNull())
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

test('a protected recording is opened to everyone only on purpose', async () => {
  const { user, world } = renderApp(`${base}/session-0`, (prepared) => void replay(prepared).sharing.set('session-0', { ...link, password_required: true }))
  await user.click(await screen.findByRole('button', { name: 'Share' }))
  await user.click(await screen.findByRole('button', { name: 'Make a new link' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Make a new link' }))
  await screen.findByText(/\/shared\/abc-new$/)
  await user.click(screen.getByRole('button', { name: 'Let everyone in' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Let everyone in' }))
  await waitFor(() => expect(replay(world).sharing.get('session-0')).toMatchObject({ enabled: true, password_required: false }))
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

test('triggers are set, and groups of PostHog are shown and can be removed', async () => {
  const { user, world } = renderApp(`${base}/settings`)
  const sent = () => world.requests.filter(({ method }) => method === 'PATCH').map(({ body }) => body)
  const pages = await screen.findByLabelText('On these pages')
  await user.type(pages, '/checkout(')
  await screen.findByText('This is not a regular expression: /checkout(')
  expect(screen.getByRole('button', { name: 'Save' })).toHaveProperty('disabled', true)
  await user.type(pages, '{Backspace}{Enter}^https://a')
  await user.type(screen.getByLabelText('Never on these pages'), '/admin')
  await user.click(screen.getByRole('combobox', { name: 'For people with this feature flag' }))
  const [flag] = await screen.findAllByRole('option')
  const key = flag?.textContent ?? ''
  await user.click(flag as HTMLElement)
  await user.type(screen.getByLabelText('Only this variant of the flag'), 'test')
  await user.click(screen.getByRole('combobox', { name: 'Of page, event, flag and share of sessions' }))
  await user.click(await screen.findByRole('option', { name: 'One is enough' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('Recording settings saved')
  expect(sent()).toMatchObject([
    {
      settings: {
        session_recording_url_trigger_config: [{ url: '/checkout', matching: 'regex' }, { url: '^https://a', matching: 'regex' }],
        session_recording_url_blocklist_config: [{ url: '/admin', matching: 'regex' }],
        session_recording_linked_flag: { key, variant: 'test' },
        session_recording_trigger_match_type_config: 'any',
      },
    },
  ])

  const groups = [{ id: 'g', name: 'Pay', sampleRate: 0.5, conditions: { matchType: 'any', events: ['paid', { name: 'tried' }], urls: [{ url: '/pay', matching: 'regex' as const }], flag: 'new' } }]
  const saved = { settings: { session_recording_trigger_groups: { version: 2, groups }, session_recording_event_trigger_config: ['a'] } }
  expect(toValues(saved)).toMatchObject({ groups, events: ['a'], match: 'all', flag: null })
  expect(toBody({ groups: null, events: [], flag: null }, saved)).toEqual({
    settings: { session_recording_trigger_groups: null, session_recording_event_trigger_config: [], session_recording_linked_flag: null },
  })
  expect(toBody({ sample: '12.5' }, saved).settings?.session_recording_sample_rate).toBe('0.125')
})

test('leaves out test users if that is usual in the project, but not when it is about one person', async () => {
  const { user, world, router } = renderApp(base, (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  const last = () => new URLSearchParams(world.requests.findLast(({ path }) => path.endsWith('/session_recordings'))?.query).get('filter_test_accounts')
  await waitFor(() => expect(last()).toBe('true'))
  await user.click(screen.getByRole('button', { name: 'Filters' }))
  await user.click(screen.getByRole('checkbox', { name: 'Leave out internal and test users' }))
  await user.click(screen.getByRole('button', { name: 'Apply filters' }))
  await waitFor(() => expect(last()).toBeNull())
  expect(router.state.location.search).toMatchObject({ withoutTests: false })
  await user.click(screen.getByRole('button', { name: 'Clear filters' }))
  await screen.findByRole('button', { name: 'Filters' })
  expect(router.state.location.search).not.toHaveProperty('withoutTests')
  await router.navigate({ to: '/project/$teamId/replay', params: { teamId: 1 }, search: { distinct_id: 'ann' } })
  await waitFor(() => expect(last()).toBeNull())
})
