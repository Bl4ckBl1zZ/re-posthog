import { screen, waitFor, within } from '@testing-library/react'
import { beforeEach, expect, test, vi } from 'vitest'

import { experiments } from '@/features/experiments/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { dashboards } from '../mock'

vi.setConfig({ testTimeout: 30_000 })
// The first widget of a kind loads its code.
const SLOW = { timeout: 10_000 }

beforeEach(() => {
  class InSight {
    constructor(private readonly tell: IntersectionObserverCallback) {}
    observe(target: Element) {
      queueMicrotask(() => this.tell([{ isIntersecting: true, target } as unknown as IntersectionObserverEntry], this as never))
    }
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('IntersectionObserver', InSight)
})

type Wanted = Record<string, { type: string; config?: Record<string, unknown>; unnamed?: boolean }>

/** The second dashboard, with these widgets by their names. */
const withWidgets = (widgets: Wanted, prepare?: (world: World) => void) => (world: World) => {
  const [, marketing] = dashboards(world).items
  marketing?.tiles.push(
    ...Object.entries(widgets).map(([name, { type, config = {}, unnamed }], index) => ({
      id: index + 1, layouts: {}, color: null, text: null, insight: null, widget: { widget_type: type, name: unnamed ? '' : name, description: '', config },
    })),
  )
  prepare?.(world)
}
const PAGE = '/project/1/dashboard/2'

test('recordings, errors, experiments and logs with the settings of the widget', async () => {
  const { world } = renderApp(
    PAGE,
    withWidgets({
      Videos: { type: 'session_replay_list', config: { limit: 3, orderBy: 'click_count', widgetFilters: { a: { propertyName: 'env', operator: 'exact', value: 'live' } }, filterTestAccounts: true } },
      Bugs: { type: 'error_tracking_list', config: { status: 'all', orderBy: 'users', limit: 4, filterTestAccounts: false } },
      Trials: { type: 'experiments_list', config: { status: 'running' } },
      Lines: { type: 'logs_list', config: { limit: 7, severityLevels: ['error'], orderBy: 'earliest' } },
    }),
  )
  expect((await within(await screen.findByRole('table', { name: 'Videos' }, SLOW)).findAllByRole('link')).length).toBeGreaterThan(0)
  await screen.findByRole('table', { name: 'Bugs' }, SLOW)
  await screen.findByRole('table', { name: 'Trials' }, SLOW)
  await screen.findByRole('table', { name: 'Lines' }, SLOW)
  const recordings = world.requests.find(({ path }) => path.endsWith('/session_recordings'))
  const query = new URLSearchParams(recordings?.query)
  expect(query.get('limit')).toBe('3')
  expect(query.get('order')).toBe('click_count')
  expect(query.get('filter_test_accounts')).toBe('true')
  expect(JSON.parse(query.get('properties') ?? '')).toEqual([{ type: 'event', key: 'env', operator: 'exact', value: ['live'] }])
  expect(sent(world, 'POST', '/api/projects/1/error_tracking/issues/query')[0]).toMatchObject({ status: null, order_by: 'users', limit: 4, filter_test_accounts: false })
  expect(sent(world, 'POST', '/api/projects/1/logs/query/')[0]).toMatchObject({ query: { limit: 7, severityLevels: ['error'], orderBy: 'earliest' } })
  expect(world.requests.find(({ path }) => path.endsWith('/experiments/'))?.query).toContain('status=running')
})

test('events, a survey and an experiment', async () => {
  const { world } = renderApp(
    PAGE,
    withWidgets({
      Feed: { type: 'activity_events_list', config: { eventName: '$pageview', limit: 5, filterTestAccounts: false } },
      Survey: { type: 'survey_results', config: { surveyId: '0190aaaa-0000-7000-8000-000000000001' } },
      Trial: { type: 'experiment_results', config: { experimentId: 1 } },
      Nobody: { type: 'survey_results' },
      Gone: { type: 'experiment_results', config: { experimentId: 987_654 } },
    }),
  )
  await screen.findByRole('table', { name: 'Feed' }, SLOW)
  const bodies = () => world.requests.filter(({ path }) => path.endsWith('/query/')).map(({ body }) => body.query as Record<string, unknown>)
  expect(bodies().find(({ kind }) => kind === 'EventsQuery')).toMatchObject({ event: '$pageview', limit: 5, after: '-24h' })
  await screen.findByRole('table', { name: /^Responses to/ }, SLOW)
  expect((await screen.findByRole('link', { name: 'Trial' }, SLOW)).getAttribute('href')).toBe('/project/1/experiments/1')
  await waitFor(() => expect(bodies().filter(({ kind }) => kind === 'ExperimentQuery').length).toBeGreaterThan(0), SLOW)
  await screen.findByText('No survey is chosen', {}, SLOW)
  await screen.findByText('This experiment does not exist', {}, SLOW)
})

test('an old metric of an experiment has a note and no numbers', async () => {
  const { world } = renderApp(
    PAGE,
    withWidgets({ Trial: { type: 'experiment_results', config: { experimentId: 1 } } }, (prepared) => {
      const [item] = experiments(prepared).items
      if (!item) return
      item.metrics = [{ kind: 'ExperimentTrendsQuery', name: 'Old views' }]
      item.metrics_secondary = []
    }),
  )
  const metric = await screen.findByRole('region', { name: 'Old views' }, SLOW)
  expect(within(metric).getByText(/older version of PostHog and cannot be calculated here/)).toBeTruthy()
  expect(within(metric).queryByRole('table')).toBeNull()
  expect(world.requests.filter(({ body }) => (body?.query as { kind?: string } | undefined)?.kind === 'ExperimentQuery')).toEqual([])
})

test('who may not see recordings does not see them here, and the others are still there', async () => {
  let release = () => {}
  const waiting = new Promise<void>((resolve) => (release = resolve))
  const { world } = renderApp(
    PAGE,
    withWidgets(
      { Videos: { type: 'session_replay_list', config: { filterTestAccounts: false } }, Bugs: { type: 'error_tracking_list', config: { filterTestAccounts: false } }, Trials: { type: 'experiments_list' } },
      (prepared) => {
        prepared.intercept = ({ path }) => {
          if (path.endsWith('/session_recordings')) return fail(403, 'permission_denied', 'You may not do this.')
          // A slow one.
          if (path.endsWith('/issues/query')) return waiting.then(() => fail(503, 'unavailable', 'The database is busy.'))
          return undefined
        }
      },
    ),
  )
  await screen.findByText('You may not see this', {}, SLOW)
  await screen.findByRole('table', { name: 'Trials' }, SLOW)
  expect(screen.queryByRole('table', { name: 'Videos' })).toBeNull()
  release()
  await screen.findByText('The server is busy', {}, SLOW)
  world.intercept = null
})

test('settings and kinds that are not known are kept and named, and nothing wrong is shown', async () => {
  const { world } = renderApp(
    PAGE,
    withWidgets({
      Videos: { type: 'session_replay_list', config: { futureFilter: { a: 1 } } },
      Numbers: { type: 'metrics_table', config: { columns: [] } },
      Later: { type: 'made_up_later' },
    }),
  )
  await screen.findByText(/uses futureFilter, which this server cannot apply/, {}, SLOW)
  expect(screen.getAllByText(/cannot show this kind of widget/)).toHaveLength(2)
  expect(world.requests.some(({ path }) => path.endsWith('/session_recordings'))).toBe(false)
})

test('public pages show the name of a widget and ask for nothing', async () => {
  const { world } = renderApp(
    '/shared/abc',
    withWidgets({ Videos: { type: 'session_replay_list' }, Bugs: { type: 'error_tracking_list' } }, (prepared) => {
      prepared.signedIn = false
      dashboards(prepared).sharing.set('dashboards/2', { enabled: true, access_token: 'abc', password_required: false, share_passwords: [], settings: {} })
    }),
  )
  await screen.findByRole('heading', { name: 'Videos' })
  expect(screen.getAllByText('This is only shown to people with an account.')).toHaveLength(2)
  expect(world.requests.every(({ path }) => path.startsWith('/api/shared/'))).toBe(true)
})

test('kinds with the same settings and no name of their own do not get each other’s lists', async () => {
  const config = { limit: 5, filterTestAccounts: false }
  renderApp(PAGE, withWidgets({ a: { type: 'session_replay_list', config, unnamed: true }, b: { type: 'error_tracking_list', config, unnamed: true } }))
  await screen.findByRole('columnheader', { name: 'Exceptions' }, SLOW)
  expect(within(screen.getByRole('table', { name: 'Recent recordings' })).getByRole('columnheader', { name: 'Clicks' })).toBeTruthy()
})

const CHANGES = '/api/projects/1/dashboards/2/'

/** Puts one list of this kind on the dashboard. */
const addWidget = async (user: ReturnType<typeof renderApp>['user'], kind: string) => {
  await user.click(await screen.findByRole('button', { name: 'Add' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Widget' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add widgets' }, SLOW)
  await user.click(within(dialog).getByRole('checkbox', { name: new RegExp(`^${kind}`) }))
  await user.click(within(dialog).getByRole('button', { name: 'Add widget' }))
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Add widgets' })).toBeNull())
}
/** An empty dashboard has no menu "Add". */
const WITH_ONE = withWidgets({ Later: { type: 'made_up_later' } })

test('several lists are added at once, and set up afterwards', async () => {
  const { user, world } = renderApp(PAGE, WITH_ONE)
  await user.click(await screen.findByRole('button', { name: 'Add' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Widget' }))
  const dialog = await screen.findByRole('dialog', { name: 'Add widgets' }, SLOW)
  await user.click(within(dialog).getByRole('checkbox', { name: /^Top issues/ }))
  await user.click(within(dialog).getByRole('checkbox', { name: /^Recent recordings/ }))
  await user.click(within(dialog).getByRole('button', { name: 'Add 2 widgets' }))
  await waitFor(() => expect(sent(world, 'PATCH', CHANGES)).toHaveLength(1))
  const [added] = sent(world, 'PATCH', CHANGES) as { tiles: { widget: { widget_type: string } }[] }[]
  expect(added?.tiles.map(({ widget }) => widget.widget_type).toSorted()).toEqual(['error_tracking_list', 'session_replay_list'])

  await user.click(await screen.findByRole('button', { name: 'Options of Top issues' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Edit settings' }))
  await user.type(await screen.findByRole('textbox', { name: 'Name' }, SLOW), 'Worst bugs')
  await user.click(screen.getByRole('combobox', { name: 'Sort by' }))
  await user.click(await screen.findByRole('option', { name: 'Severity' }))
  await user.click(screen.getByRole('combobox', { name: 'Rows' }))
  await user.click(await screen.findByRole('option', { name: '5' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await screen.findByRole('table', { name: 'Worst bugs' }, SLOW)
  expect(sent(world, 'PATCH', CHANGES).at(-1)).toMatchObject({ tiles: [{ widget: { widget_type: 'error_tracking_list', name: 'Worst bugs', config: { orderBy: 'severity', limit: 5 } } }] })
  expect(sent(world, 'POST', '/api/projects/1/error_tracking/issues/query').at(-1)).toMatchObject({ order_by: 'severity', limit: 5 })
})

test('a change of one setting keeps the others, and those that cannot be applied go only when asked', async () => {
  const filter = { a: { filterId: 'a', propertyName: 'env', optionId: 'live', operator: 'exact', value: 'live' } }
  const config = { widgetFilters: filter, dateRange: { date_from: '-3d' }, futureFilter: { a: 1 } }
  const { user, world } = renderApp(PAGE, withWidgets({ Videos: { type: 'session_replay_list', config }, Numbers: { type: 'metrics_table' } }))
  await screen.findByText(/uses futureFilter/, {}, SLOW)
  const open = async () => {
    await user.click(screen.getByRole('button', { name: 'Options of Videos' }))
    await user.click(await screen.findByRole('menuitem', { name: 'Edit settings' }))
    return screen.findByRole('dialog', { name: 'Settings of Videos' }, SLOW)
  }
  await open()
  // An unusual value from PostHog is in the list.
  expect(screen.getByRole('combobox', { name: 'Time' }).textContent).toContain('-3d')
  await user.click(screen.getByRole('combobox', { name: 'Sort by' }))
  await user.click(await screen.findByRole('option', { name: 'Clicks' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  const last = () => (sent(world, 'PATCH', CHANGES).at(-1) as { tiles: { widget: { config: unknown } }[] }).tiles[0]?.widget.config
  expect(last()).toEqual({ ...config, orderBy: 'click_count' })
  const dialog = await open()
  await user.click(within(dialog).getByRole('button', { name: 'Remove it' }))
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  await screen.findByRole('table', { name: 'Videos' }, SLOW)
  expect(last()).toEqual({ widgetFilters: filter, dateRange: { date_from: '-3d' }, orderBy: 'click_count' })
  // There is nothing to set for what is not shown.
  await user.click(screen.getByRole('button', { name: 'Options of Numbers' }))
  await screen.findByRole('menuitem', { name: 'Remove from dashboard' })
  expect(screen.queryByRole('menuitem', { name: 'Edit settings' })).toBeNull()
})

test.each([
  ['Recent recordings', 'Only from the playlist'],
  ['Recent events', 'Event'],
  ['Experiments', 'Made by'],
  ['Experiment results', 'Experiment'],
  ['Survey results', 'Survey'],
  ['Recent logs', 'Saved view'],
])('the settings of %s can be opened', async (kind, field) => {
  const { user } = renderApp(PAGE, WITH_ONE)
  await addWidget(user, kind)
  await user.click(await screen.findByRole('button', { name: `Options of ${kind}` }, SLOW))
  await user.click(await screen.findByRole('menuitem', { name: 'Edit settings' }))
  await screen.findByRole('combobox', { name: field }, SLOW)
})
