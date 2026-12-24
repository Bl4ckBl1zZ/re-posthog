import { screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, expect, test } from 'vitest'

import { comment, discussions } from '@/features/discussion/mock'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { replay } from './mock'
import { forgetPreferences, preferences, setPreferences } from './preferences'
import { savedFilterOf } from './saved'

const base = '/project/1/replay'

beforeEach(forgetPreferences)
afterEach(forgetPreferences)

const lastQuery = (world: World) =>
  new URLSearchParams(world.requests.findLast(({ method, path }) => method === 'GET' && path.endsWith('/session_recordings'))?.query)
const list = (name = 'Recordings') => screen.findByRole('list', { name })
const row = async (name: string) => within(await list()).findByRole('button', { name })

test('the list and the player are on one page, and a click changes the player', async () => {
  const { user, router, world } = renderApp(base)
  await user.click(await row('visitor-1001'))
  expect(router.state.location.pathname).toBe(base)
  expect(router.state.location.search).toMatchObject({ sessionRecordingId: 'session-1' })
  expect(await screen.findByRole('region', { name: 'Player' })).toBeTruthy()
  await waitFor(() => expect(world.requests.some(({ path }) => path.endsWith('/session-1/blocks'))).toBe(true))
  // The one below comes next.
  const [button] = await screen.findAllByRole('button', { name: 'Next: visitor-1002 (N)' })
  await user.click(button as HTMLElement)
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sessionRecordingId: 'session-2' }))
})

test('the controls of the player can lie over the recording', async () => {
  const { user } = renderApp(base)
  const player = await screen.findByRole('region', { name: 'Player' })
  expect(player.querySelector('[data-floats]')).toBeNull()
  // With one window there is nothing to choose, and the box says so.
  expect(screen.getByTitle('There is only one window')).toBeTruthy()
  await user.click(within(player).getByRole('button', { name: 'More actions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Float controls over recording' }))
  expect(player.querySelector('[data-floats]')).not.toBeNull()
  expect(preferences().floats).toBe(true)
  await user.click(within(player).getByRole('button', { name: 'More actions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Pin controls below recording' }))
  expect(player.querySelector('[data-floats]')).toBeNull()
})

test('the first recording opens by itself, with short visits hidden', async () => {
  const { world, router } = renderApp(base)
  await waitFor(() => expect(world.requests.some(({ path }) => path.endsWith('/session-0/blocks'))).toBe(true))
  expect(router.state.location.search).not.toHaveProperty('sessionRecordingId')
  expect(lastQuery(world).get('active_seconds_min')).toBe('5')
  expect(lastQuery(world).get('date_from')).toMatch(/^\d{4}-.*Z$/)
})

test('filters of an address are chips, and each can be taken away', async () => {
  const { user, world, router } = renderApp(`${base}?errors=true&min=90`)
  const chips = await screen.findByRole('group', { name: 'Filters that are on' })
  expect(within(chips).getByText('Console: errors')).toBeTruthy()
  expect(lastQuery(world).get('duration_min')).toBe('90')
  expect(lastQuery(world).get('console_errors_min')).toBe('1')
  await user.click(within(chips).getByRole('button', { name: /Remove.*Console: errors/ }))
  await waitFor(() => expect(lastQuery(world).get('console_errors_min')).toBeNull())
  expect(router.state.location.search).toMatchObject({ min: 90 })
  expect(router.state.location.search).not.toHaveProperty('errors')
})

test('the old names of the list are not taken for recordings', async () => {
  const { router } = renderApp('/project/1/replay/recent?errors=true')
  await row('visitor-1004')
  expect(router.state.location).toMatchObject({ pathname: '/project/1/replay', search: { errors: true } })
})

test('filters count at once, without a button', async () => {
  const { user, world } = renderApp(base)
  await row('visitor-1001')
  await user.click(screen.getByRole('button', { name: 'Filters' }))
  await user.click(await screen.findByRole('switch', { name: 'Leave out internal and test users' }))
  await waitFor(() => expect(lastQuery(world).get('filter_test_accounts')).toBe('true'))
  await user.click(screen.getByRole('combobox', { name: 'Match' }))
  await user.click(await screen.findByRole('option', { name: 'any' }))
  await waitFor(() => expect(lastQuery(world).get('match')).toBe('any'))
})

test('the filters are there again when somebody comes back', async () => {
  const { user, router } = renderApp(`${base}?errors=true`)
  await screen.findByText('Console: errors')
  const tabs = screen.getByRole('navigation', { name: 'Session replay' })
  await user.click(within(tabs).getByRole('link', { name: 'Collections' }))
  await screen.findByRole('heading', { name: 'Collections' })
  await router.navigate({ to: '/project/$teamId/replay', params: { teamId: 1 } })
  await waitFor(() => expect(router.state.location.search).toMatchObject({ errors: true }))
})

test('sorts on the server and loads more', async () => {
  const { user, world } = renderApp(`${base}?from=all`)
  await row('visitor-1001')
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  await row('visitor-1026')
  expect(lastQuery(world).get('date_from')).toBe('all')
  await user.click(screen.getByRole('button', { name: /^Sort and show/ }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Clicks' }))
  await waitFor(() => expect(lastQuery(world).get('order')).toBe('click_count'))
})

test('hides what was watched, also after a reload', async () => {
  const { user, world } = renderApp(base)
  await row('visitor-1001')
  await user.click(screen.getByRole('button', { name: /^Sort and show/ }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Hide my viewed' }))
  await waitFor(() => expect(lastQuery(world).get('hide_viewed')).toBe('mine'))
  expect(preferences().hideViewed).toBe('mine')
})

test('several recordings are marked as watched, and that can be undone', async () => {
  const { user, world } = renderApp(base)
  await row('visitor-1001')
  await user.click(screen.getByRole('button', { name: 'Select' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select the recording of visitor-1001' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select the recording of visitor-1003' }))
  await user.click(screen.getByRole('button', { name: 'Mark as watched' }))
  await screen.findByText('2 recordings marked as watched')
  const viewed = (index: number) => replay(world).recordings[index]?.viewed
  expect([viewed(1), viewed(2), viewed(3)]).toEqual([true, false, true])
  await user.click(screen.getByRole('button', { name: 'Undo' }))
  await waitFor(() => expect([viewed(1), viewed(3)]).toEqual([false, false]))
})

test('deletes what is selected, after asking', async () => {
  const { user, world } = renderApp(base)
  await row('visitor-1001')
  await user.click(screen.getByRole('button', { name: 'Select' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select the recording of visitor-1001' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select the recording of visitor-1002' }))
  await user.click(within(await screen.findByRole('region', { name: 'Recordings' })).getByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete 2 recordings' }))
  await waitFor(() => expect(replay(world).recordings).toHaveLength(58))
  await waitFor(async () => expect(within(await list()).queryByRole('button', { name: 'visitor-1001' })).toBeNull())
})

test('filters are saved, and changes to a saved one can be taken back', async () => {
  const { user, world, router } = renderApp(`${base}?errors=true`)
  await user.click(await screen.findByRole('button', { name: 'All recordings' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Save current filters' }))
  await user.type(await screen.findByLabelText('Name'), 'With errors')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByText('With errors is saved')
  expect(replay(world).playlists.at(-1)).toMatchObject({ name: 'With errors', filters: { search: { errors: true } } })
  await waitFor(() => expect(router.state.location.search).toMatchObject({ savedFilterId: 'pl-4' }))
  const chips = await screen.findByRole('group', { name: 'Filters that are on' })
  await user.click(within(chips).getByRole('button', { name: /Remove.*Console: errors/ }))
  await screen.findByText('Saved filter changed.')
  await user.click(screen.getByRole('button', { name: 'Revert' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ errors: true, savedFilterId: 'pl-4' }))
})

test('a link to a saved filter of PostHog brings its filters', async () => {
  const { router } = renderApp(`${base}/playlists/pl-posthog`)
  await waitFor(() => expect(router.state.location.pathname).toBe(base))
  await waitFor(() =>
    expect(router.state.location.search).toMatchObject({ savedFilterId: 'pl-posthog', from: '-14d', active: true, min: 25.001, withoutTests: true }),
  )
})

test('leaves out test users if that is usual in the project, but not when it is about one person', async () => {
  const { user, world, router } = renderApp(base, (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  await waitFor(() => expect(lastQuery(world).get('filter_test_accounts')).toBe('true'))
  await user.click(await screen.findByRole('button', { name: 'Filters' }))
  await user.click(await screen.findByRole('switch', { name: 'Leave out internal and test users' }))
  await waitFor(() => expect(lastQuery(world).get('filter_test_accounts')).toBeNull())
  expect(router.state.location.search).toMatchObject({ withoutTests: false })
  await user.click(screen.getByRole('button', { name: 'Reset filters' }))
  await waitFor(() => expect(router.state.location.search).not.toHaveProperty('withoutTests'))
  await router.navigate({ to: '/project/$teamId/replay', params: { teamId: 1 }, search: { distinct_id: 'ann' } })
  await waitFor(() => expect(lastQuery(world).get('distinct_id')).toBe('ann'))
  expect(lastQuery(world).get('filter_test_accounts')).toBeNull()
})

test('a fault of the server is shown', async () => {
  renderApp(base, (world) => {
    world.intercept = ({ path }) =>
      path.endsWith('/session_recordings') ? Response.json({ detail: 'No access.' }, { status: 403 }) : undefined
  })
  expect(await screen.findByText('No access.')).toBeTruthy()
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
    search: {
      from: '-21d',
      events: ['paid'],
      event_filters: [{ event: '$pageview', properties: [{ type: 'event', key: 'a' }] }, { action: 7, name: 'Bought' }],
      properties: [{ key: 'email', type: 'person' }],
      levels: ['error'],
      console: 'oops',
      min: 60.001,
      active: false,
    },
    missing: [],
  })
  // One of them is enough.
  const either = { type: 'OR', values: [{ type: 'events', id: 'paid' }, { type: 'recording', key: 'click_count', operator: 'gt', value: 3 }] }
  expect(read({ filter_group: either })).toMatchObject({ search: { match: 'any', events: ['paid'], clicks: 4 }, missing: [] })
  const moved = { type: 'recording', key: 'mouse_activity_count', operator: 'gte', value: 40 }
  expect(read({ filter_group: moved })).toMatchObject({ search: { mouse: 40 }, missing: [] })
  // But not as a part of others.
  const inside = { type: 'AND', values: [{ type: 'events', id: 'left' }, either] }
  expect(read({ filter_group: inside })?.missing).toEqual(['event paid or recording click_count'])
  const visited = { type: 'recording', key: 'visited_page', operator: 'icontains', value: '/pay' }
  expect(read({ filter_group: visited, person_uuid: 'u', session_ids: ['a'] })).toMatchObject({
    search: { person: 'u', properties: [{ type: 'event', key: '$current_url', operator: 'icontains', value: '/pay' }] },
    missing: ['session_ids'],
  })
  const said = (operator: string) => read({ filter_group: { type: 'recording', key: 'comment_text', operator, value: 'pay' } })
  expect([said('icontains'), said('is_set')]).toMatchObject([{ search: { comment: 'pay' } }, { search: { commented: true } }])
  expect(said('is_not_set')?.missing).toEqual(['recording comment_text'])
})

test('a collection plays in place, and loses a recording', async () => {
  const { user, world, router } = renderApp(`${base}/playlists/pl-errors`)
  const rows = await list('Recordings in this collection')
  await user.click(await within(rows).findByRole('button', { name: 'visitor-1004' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sessionRecordingId: 'session-4' }))
  expect(router.state.location.pathname).toBe(`${base}/playlists/pl-errors`)
  await user.click(screen.getByRole('button', { name: 'Select' }))
  await user.click(screen.getByRole('checkbox', { name: 'Select the recording of visitor-1004' }))
  await user.click(screen.getByRole('button', { name: 'More for the selected' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Remove from this collection' }))
  await waitFor(() => expect(replay(world).items.get('pl-errors')).toEqual(['session-0']))
})

test('recordings are searched for and added in the collection', async () => {
  const { user, world } = renderApp(`${base}/playlists/pl-errors`)
  await list('Recordings in this collection')
  const [open] = screen.getAllByRole('button', { name: 'Add recordings' })
  await user.click(open as HTMLElement)
  const dialog = await screen.findByRole('dialog', { name: 'Add recordings to Broken checkouts' })
  await user.click(await within(dialog).findByRole('checkbox', { name: 'Select the recording of visitor-1001' }))
  await user.click(within(dialog).getByRole('checkbox', { name: 'Select the recording of visitor-1002' }))
  await user.click(within(dialog).getByRole('button', { name: 'Add 2 recordings' }))
  await waitFor(() => expect(replay(world).items.get('pl-errors')).toEqual(['session-0', 'session-4', 'session-1', 'session-2']))
})

test('collections are found, pinned, deleted and brought back', async () => {
  const { user, world } = renderApp(`${base}/playlists`)
  const table = await screen.findByRole('table', { name: 'Your collections' })
  await within(table).findByRole('link', { name: 'Broken checkouts' })
  // Saved filters are with the list of recordings.
  expect(within(table).queryByText('Long and with errors')).toBeNull()
  await user.click(within(table).getByRole('button', { name: 'Unpin Broken checkouts' }))
  await waitFor(() => expect(replay(world).playlists.find(({ short_id }) => short_id === 'pl-errors')?.pinned).toBe(false))
  await user.click(within(table).getByRole('button', { name: /^(More|Actions)/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete collection' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Broken checkouts' })).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await screen.findByRole('link', { name: 'Broken checkouts' })
  await user.type(screen.getByRole('searchbox', { name: 'Search for collections' }), 'zzz')
  await screen.findByText('Nothing found')
})

test('a new collection opens at once, but a link to a new one asks first', async () => {
  const { user, world, router } = renderApp(`${base}/playlists?new=true`)
  const before = replay(world).playlists.length
  await user.type(await screen.findByLabelText('Name'), 'Odd clicks')
  expect(replay(world).playlists).toHaveLength(before)
  await user.click(screen.getByRole('button', { name: 'Create' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(`${base}/playlists/pl-4`))
  await screen.findByText('No recordings in this collection')
  await router.navigate({ to: '/project/$teamId/replay/playlists', params: { teamId: 1 } })
  await user.click(await screen.findByRole('button', { name: 'New collection' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(`${base}/playlists/pl-5`))
})

test('the watch history is a collection that is there already', async () => {
  const { world } = renderApp(`${base}/collections/history`, (prepared) => {
    replay(prepared).history = ['session-3', 'session-1']
  })
  const rows = await list('Watch history')
  const names = (await within(rows).findAllByRole('button', { name: /^visitor/ })).map((button) => button.textContent)
  expect(names).toEqual(['visitor-1003', 'visitor-1001'])
  expect(world.requests.some(({ path }) => path.endsWith('/built_in_playlists/history/recordings'))).toBe(true)
})

test('a comment and an emoji are written with their moment', async () => {
  const { user, world } = renderApp(`${base}/session-0?t=5`)
  await user.click(await screen.findByRole('button', { name: 'React with an emoji (E)' }))
  await user.click(await screen.findByRole('button', { name: 'React with 🔥' }))
  await waitFor(() => expect(discussions(world).comments).toHaveLength(1))
  const [written] = discussions(world).comments
  expect(written).toMatchObject({ scope: 'Replay', item_id: 'session-0', content: '🔥' })
  const start = Date.parse(replay(world).recordings[0]?.start_time ?? '')
  // It may have played on a little until the click.
  expect(Date.parse(written?.item_time ?? '') - start).toBeGreaterThanOrEqual(5000)
})

test('recordings are found by their comments', async () => {
  const said = (id: string, item_id: string, content: string) => comment({ id, item_id, content, scope: 'Replay' })
  const { user, world } = renderApp(`${base}?commented=true`, (prepared) => {
    discussions(prepared).comments = [said('a', 'session-1', 'The button is broken'), said('b', 'session-3', 'Fine')]
  })
  await row('visitor-1003')
  expect(within(await list()).getAllByRole('button', { name: /^visitor/ })).toHaveLength(2)
  await user.click(screen.getByRole('button', { name: 'Has comments' }))
  await user.type(await screen.findByLabelText('Text in a comment. Empty for any'), 'BUTTON{Enter}')
  await waitFor(() => expect(lastQuery(world).get('comment_text')).toBe('BUTTON'))
  expect(lastQuery(world).get('commented')).toBeNull()
  await waitFor(async () => expect(within(await list()).queryByRole('button', { name: 'visitor-1003' })).toBeNull())
})

test('recordings with comments are a collection that is there already', async () => {
  renderApp(`${base}/collections/commented`, (prepared) => {
    discussions(prepared).comments = [comment({ id: 'a', item_id: 'session-3', content: 'Look', scope: 'Replay' })]
  })
  expect(await within(await list('Commented recordings')).findByRole('button', { name: 'visitor-1003' })).toBeTruthy()
})

test('a remembered search is in the box of the collections too', async () => {
  const { user, router } = renderApp(`${base}/playlists`)
  await user.type(await screen.findByRole('searchbox', { name: 'Search for collections' }), 'broken')
  await waitFor(() => expect(router.state.location.search).toMatchObject({ search: 'broken' }))
  await router.navigate({ to: '/project/$teamId/replay', params: { teamId: 1 } })
  await row('visitor-1001')
  await router.navigate({ to: '/project/$teamId/replay/playlists', params: { teamId: 1 } })
  await waitFor(() => expect(screen.getByRole<HTMLInputElement>('searchbox', { name: 'Search for collections' }).value).toBe('broken'))
})

test('a recording is shared with a link, and with another one', async () => {
  const { user, world } = renderApp(`${base}/session-0`)
  await user.click(await screen.findByRole('button', { name: 'Share' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Share public link' }))
  await user.click(await screen.findByRole('switch', { name: 'Share with a link' }))
  await screen.findByTitle(/\/shared\/link-session-0/)
  const { sharing } = replay(world)
  expect(sharing.get('session-0')).toMatchObject({ enabled: true })
  await user.click(screen.getByRole('switch', { name: 'Show the inspector' }))
  await waitFor(() => expect(sharing.get('session-0')).toMatchObject({ show_inspector: false }))
  await user.click(screen.getByRole('button', { name: 'Make a new link' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Make a new link' }))
  await waitFor(() => expect(sharing.get('session-0')?.access_token).toBe('link-session-0-new'))
  await user.click(screen.getByRole('switch', { name: 'Share with a link' }))
  await waitFor(() => expect(sharing.get('session-0')).toMatchObject({ enabled: false }))
  await waitFor(() => expect(screen.queryByTitle(/\/shared\//)).toBeNull())
})

const link = { enabled: true, access_token: 'abc', created_at: null, password_required: false }

test('a shared recording opens without an account and asks for nothing else', async () => {
  const { user, world } = renderApp('/shared/abc', (prepared) => {
    prepared.signedIn = false
    replay(prepared).sharing.set('session-0', link)
  })
  expect(await screen.findByRole('heading', { name: 'Session recording' })).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: /^Network/ }))
  expect(screen.queryByText(/anna0/)).toBeNull()
  expect(screen.queryByRole('button', { name: /^Events/ })).toBeNull()
  for (const { path } of world.requests) expect(path).toMatch(/^\/api\/(shared\/abc\/|shared_recordings\/abc)/)
})

test('a protected recording is opened to everyone only on purpose', async () => {
  const { user, world } = renderApp(`${base}/session-0`, (prepared) => void replay(prepared).sharing.set('session-0', { ...link, password_required: true }))
  await user.click(await screen.findByRole('button', { name: 'Share' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Share public link' }))
  await user.click(await screen.findByRole('button', { name: 'Let everyone in' }))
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

const setDev = () => setPreferences({ isDev: true })

test('events, console and requests are one list, and a filter of it is remembered', async () => {
  setDev()
  const { user } = renderApp(`${base}/session-0`)
  const inspector = await screen.findByRole('complementary', { name: 'Dev mode' })
  const events = await within(inspector).findByRole('button', { name: /^Events/ })
  expect(events.getAttribute('aria-pressed')).toBe('true')
  await user.click(events)
  await waitFor(() => expect(preferences().events).toEqual([]))
  await user.click(within(inspector).getByRole('button', { name: /^Network/ }))
  expect(preferences().network).toEqual(['fetch', 'doc'])
})

test('a recording is put into a collection that does not have it, and taken out again', async () => {
  const { user, world } = renderApp(`${base}/session-0`)
  await user.click(await screen.findByRole('button', { name: /^Add to collection/ }))
  const box = await screen.findByRole('checkbox', { name: 'Broken checkouts' })
  expect(box.getAttribute('aria-checked')).toBe('true')
  await user.click(box)
  await waitFor(() => expect(replay(world).items.get('pl-errors')).toEqual(['session-4']))
})

const settings = `${base}/settings`
const patches = (world: World) => sent(world, 'PATCH', '/api/environments/1/')

test('each setting is saved at once', async () => {
  const { user, world } = renderApp(settings)
  await user.click(await screen.findByRole('switch', { name: 'Record user sessions' }))
  await waitFor(() => expect(patches(world)).toEqual([{ session_recording_opt_in: true }]))
  await user.click(screen.getByRole('switch', { name: 'Capture console logs' }))
  await waitFor(() => expect(patches(world)).toHaveLength(2))
  expect(patches(world)[1]).toEqual({ settings: { capture_console_log_opt_in: true } })
  await user.click(screen.getByRole('switch', { name: 'Capture network requests' }))
  // What can hold personal data asks first.
  await user.click(await screen.findByRole('switch', { name: 'Capture bodies' }))
  expect(patches(world)).toHaveLength(3)
  await user.click(await screen.findByRole('button', { name: 'Capture bodies' }))
  await waitFor(() => expect(patches(world)[3]).toEqual({ settings: { session_recording_network_payload_capture_config: { recordBody: true } } }))
})

test('patterns for addresses are added one by one', async () => {
  const { user, world } = renderApp(settings)
  const add = await screen.findByRole('button', { name: 'Add to: Start on these pages', hidden: true })
  await user.click(add)
  const box = screen.getByRole('textbox', { name: 'Regular expression for the address', hidden: true })
  await user.type(box, '/checkout(')
  await screen.findByText('This is not a regular expression')
  await user.type(box, '{Backspace}{Enter}')
  await waitFor(() =>
    expect(patches(world)).toEqual([{ settings: { session_recording_url_trigger_config: [{ url: '/checkout', matching: 'regex' }] } }]),
  )
})

test('a trigger group is made, changed and deleted', async () => {
  const { user, world } = renderApp(settings)
  await user.click(await screen.findByRole('button', { name: 'Add group' }))
  await user.type(screen.getByLabelText('Group name'), 'Pay')
  const share = screen.getAllByLabelText('Share of sessions (percent)')[0] as HTMLElement
  await user.clear(share)
  await user.type(share, '50')
  await user.click(screen.getByRole('button', { name: 'Save group' }))
  await waitFor(() => expect(patches(world)).toHaveLength(1))
  expect(patches(world)[0]).toMatchObject({
    settings: { session_recording_trigger_groups: { version: 2, groups: [{ name: 'Pay', sampleRate: 0.5, conditions: { matchType: 'any' } }] } },
  })
  await user.click(await screen.findByRole('button', { name: 'Delete Pay' }))
  await user.click(await screen.findByRole('button', { name: 'Delete and record all sessions' }))
  await waitFor(() => expect(patches(world)).toHaveLength(2))
  // Without a group, the older conditions would come back.
  expect(patches(world)[1]).toMatchObject({ settings: { session_recording_trigger_groups: { groups: [{ sampleRate: 1 }] } } })
})
