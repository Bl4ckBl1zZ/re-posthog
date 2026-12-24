import { screen, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { flags } from '@/features/flags/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import type { ComparedVariant, Experiment, Metric, OldMetric } from './api'
import { moved, orderChange, placedMetrics, toOtherSection, without } from './metric-lists'
import { experiments } from './mock'
import { sizingOf } from './planning'
import { daysLeft, daysRun } from './remaining'
import { valueOf, verdict } from './results'
import { split, variantsProblem, withShare } from './variants-editor'

const LIST = '/project/1/experiments'
const API = '/api/projects/1/experiments/'

test('lists experiments, and finds them by status and tag', async () => {
  const { user, world } = renderApp(LIST)
  expect(await screen.findByRole('link', { name: /^Green button/ })).toBeTruthy()
  expect(screen.queryByRole('link', { name: /^Old banner/ })).toBeNull()
  await user.click(screen.getByRole('combobox', { name: 'Status' }))
  await user.click(await screen.findByRole('option', { name: 'Draft' }))
  expect(await screen.findByRole('link', { name: /^Short form/ })).toBeTruthy()
  await vi.waitFor(() => expect(screen.queryByRole('link', { name: /^Green button/ })).toBeNull())
  await user.click(screen.getByRole('combobox', { name: 'Archived' }))
  await user.click(await screen.findByRole('option', { name: 'Archived' }))
  await user.click(screen.getByRole('combobox', { name: 'Status' }))
  await user.click(await screen.findByRole('option', { name: 'All' }))
  expect(await screen.findByRole('link', { name: /^Old banner/ })).toBeTruthy()
  const asked = world.requests.filter(({ path }) => path === API).map(({ query }) => query)
  expect(asked.some((query) => query.includes('archived=true'))).toBe(true)
})

test('finds those with a frozen exposure by the address', async () => {
  renderApp(`${LIST}?status=exposure_frozen`, (world) => {
    const [item] = experiments(world).items
    if (item) item.status = 'exposure_frozen'
  })
  expect(await screen.findByRole('link', { name: /^Green button/ })).toBeTruthy()
  expect(screen.queryByRole('link', { name: /^Short form/ })).toBeNull()
})

test('deletes an experiment in the list, and brings it back', async () => {
  const { user, world } = renderApp(LIST)
  const row = await screen.findByRole('row', { name: /Short form/ })
  await user.click(within(row).getByRole('button', { name: /^More/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete experiment' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  await vi.waitFor(() => expect(screen.queryByRole('link', { name: /^Short form/ })).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByRole('link', { name: /^Short form/ })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}2/`)).toEqual([{ deleted: true }, { deleted: false }])
})

test('makes a draft in three steps and launches it', async () => {
  const { user, world, router } = renderApp(`${LIST}?new=true`)
  await user.type(await screen.findByLabelText('Name'), 'Big Text!')
  await user.click(screen.getByRole('button', { name: /^Continue/ }))
  expect(await screen.findByRole('region', { name: 'Who sees which variant?' })).toBeTruthy()
  expect(router.state.location.search).toMatchObject({ step: 'variants' })
  await user.click(screen.getByRole('button', { name: 'Add variant' }))
  await user.click(screen.getByRole('button', { name: /^Continue/ }))
  await user.click(await screen.findByRole('button', { name: 'Add secondary metric' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Shared metric' }))
  await user.click(await screen.findByRole('checkbox', { name: 'Select Revenue' }))
  await user.click(screen.getByRole('button', { name: 'Add metric' }))
  await vi.waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  await screen.findByRole('heading', { name: /Big Text!/ })
  expect(sent(world, 'POST', API)).toMatchObject([
    {
      name: 'Big Text!',
      feature_flag_key: 'big-text',
      feature_flag: {
        filters: {
          multivariate: {
            variants: [
              { key: 'control', rollout_percentage: 34 },
              { key: 'test', rollout_percentage: 33 },
              { key: 'test-1', rollout_percentage: 33 },
            ],
          },
          groups: [{ rollout_percentage: 100 }],
        },
      },
      metrics: [],
      saved_metrics_ids: [{ id: 5, metadata: { type: 'secondary' } }],
    },
  ])
  await user.click(screen.getByRole('button', { name: 'Launch' }))
  expect(await screen.findByText('Running')).toBeTruthy()
  // It starts at once, and can be stopped as fast.
  expect(screen.getByRole('button', { name: 'End experiment' })).toBeTruthy()
})

test('leads to the step with a problem, and shows an error of the server', async () => {
  const { user, world } = renderApp(`${LIST}/new?step=variants`)
  const share = await screen.findByLabelText('Share of variant 1 in percent')
  await user.clear(share)
  await user.type(share, '20')
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  expect(await screen.findByText('Give the experiment a name')).toBeTruthy()
  expect(sent(world, 'POST', API)).toEqual([])
  await user.type(screen.getByLabelText('Name'), 'taken')
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  expect(await screen.findByText(/at least 2 variants/)).toBeTruthy()
})

test('uses an existing flag as it is', async () => {
  const { user, world } = renderApp(`${LIST}/new?flag=new-checkout`)
  await user.type(await screen.findByLabelText('Name'), 'Checkout')
  expect(await screen.findByRole('button', { name: 'Do not use this flag' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: /^Continue/ }))
  expect(await screen.findByText(/this step is read-only/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  await vi.waitFor(() => expect(sent(world, 'POST', API)).toHaveLength(1))
  const [body] = sent(world, 'POST', API)
  expect(body).toMatchObject({ name: 'Checkout', feature_flag_key: 'new-checkout' })
  expect(body).not.toHaveProperty('feature_flag')
})

test('shows results in one table, and why there are none', async () => {
  const { user } = renderApp(`${LIST}/1`)
  const primary = await screen.findByRole('table', { name: 'Primary metrics' })
  const good = within(primary).getByRole('rowgroup', { name: 'Order placed' })
  expect(await within(good).findByText('+21%')).toBeTruthy()
  expect(within(good).getByLabelText('Better')).toBeTruthy()
  expect(within(good).getByText('11.97%')).toBeTruthy()
  expect(within(good).getByText('99.36%')).toBeTruthy()
  const secondary = screen.getByRole('table', { name: 'Secondary metrics' })
  expect(await within(secondary).findByText(/fewer than 5 people did it/)).toBeTruthy()
  // A single primary metric is explained below as well.
  expect(await screen.findByRole('table', { name: 'Results of Order placed' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: /^Exposures/ }))
  const totals = await screen.findByRole('table', { name: 'Total exposures' })
  expect(within(totals).getByText('(excluded from analysis)')).toBeTruthy()
  expect(within(totals).getByRole('row', { name: /Total 3,049/ })).toBeTruthy()
})

test('adds a metric of its own and a shared one', async () => {
  const { user, world } = renderApp(`${LIST}/2`)
  await user.click(await screen.findByRole('button', { name: 'Add primary metric' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Single-use metric' }))
  await user.type(await screen.findByLabelText('Name'), 'Any event')
  await user.click(screen.getByRole('button', { name: 'Save metric' }))
  expect(await screen.findByRole('rowgroup', { name: 'Any event' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Add secondary metric' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Shared metric' }))
  await user.click(await screen.findByRole('checkbox', { name: 'Select Revenue' }))
  await user.click(screen.getByRole('button', { name: 'Add metric' }))
  expect(await screen.findByRole('rowgroup', { name: 'Revenue' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}2/`)).toMatchObject([
    { metrics: [{ kind: 'ExperimentMetric', metric_type: 'funnel', name: 'Any event' }], version: 0 },
    { saved_metrics_ids: [{ id: 5, metadata: { type: 'secondary' } }], version: 1 },
  ])
})

test('ends with a variant and a conclusion', async () => {
  const { user, world } = renderApp(`${LIST}/1`)
  await user.click(await screen.findByRole('button', { name: 'End experiment' }))
  const dialog = await screen.findByRole('dialog', { name: 'End experiment' })
  await user.click(within(dialog).getByRole('combobox', { name: 'Variant to keep (optional)' }))
  await user.click(await screen.findByRole('option', { name: 'test' }))
  await user.click(within(dialog).getByRole('radio', { name: /^Roll out to all users/ }))
  await user.click(within(dialog).getByRole('combobox', { name: 'Conclusion' }))
  await user.click(await screen.findByRole('option', { name: /^Won/ }))
  await user.click(within(dialog).getByRole('button', { name: 'End experiment' }))
  expect(await screen.findByText('Experiment ended, and the variant is rolled out')).toBeTruthy()
  expect(sent(world, 'POST', `${API}1/ship_variant/`)).toEqual([
    { variant_key: 'test', release_to_everyone: true, conclusion: 'won', conclusion_comment: '' },
  ])
})

test('sends only the statistics that changed, and shows a conflict', async () => {
  const { user, world } = renderApp(`${LIST}/1?tab=settings`)
  await user.click(await screen.findByRole('button', { name: 'Edit the statistics' }))
  await user.click(await screen.findByRole('radio', { name: /^Frequentist/ }))
  const item = experiments(world).items[0]
  if (item) item.version = 9
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText(/changed since you started/)).toBeTruthy()
  const [change, ...more] = sent(world, 'PATCH', `${API}1/`)
  // What was loaded is there too, so that the server can merge both changes. Sequential testing follows the project.
  expect(change).toEqual({
    stats_config: { method: 'frequentist', frequentist: { alpha: 0.05 } },
    version: 3,
    allow_unknown_events: true,
    original_experiment: expect.objectContaining({ id: 1, stats_config: { method: 'bayesian' }, saved_metrics_ids: [] }) as unknown,
  })
  expect(more).toEqual([])
})

test('shows the variants, and takes one out of the analysis', async () => {
  const { user, world } = renderApp(`${LIST}/1?tab=variants`, (state) => {
    const [item] = experiments(state).items
    const [flag] = flags(state).flags
    if (!item || !flag) return
    item.feature_flag.filters.multivariate = { variants: split(['control', 'test', 'other'].map((key) => ({ key, rollout_percentage: 0 }))) }
    flags(state).flags.push({ ...flag, id: 41, key: 'green-button' })
  })
  const table = await screen.findByRole('table', { name: 'Distribution' })
  const row = within(table).getByRole('row', { name: /^other/ })
  await user.click(within(row).getByRole('switch', { name: 'Included' }))
  await vi.waitFor(() => expect(sent(world, 'PATCH', `${API}1/`)).toMatchObject([{ excluded_variants: ['other'] }]))
  // The other one must stay.
  const last = within(table).getByRole('row', { name: /^test/ })
  expect(await within(last).findByText('At least one test variant must remain in analysis')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Manage distribution' }))
  const dialog = await screen.findByRole('dialog', { name: 'Change experiment distribution' })
  expect(within(dialog).queryByLabelText('Key of variant 1')).toBeNull()
  await user.click(within(dialog).getByRole('button', { name: 'Save distribution' }))
  await vi.waitFor(() => expect(sent(world, 'PATCH', `${API}1/`).at(-1)).toMatchObject({ update_feature_flag_params: true }))
})

test('divides the result, and shows it day by day', async () => {
  const { user } = renderApp(`${LIST}/1`, (world) => {
    const metric = experiments(world).items[0]?.metrics[0]
    if (metric?.kind === 'ExperimentMetric') metric.breakdownFilter = { breakdowns: [{ type: 'event', property: '$browser' }] }
  })
  const metric = await screen.findByRole('rowgroup', { name: 'Order placed' })
  await user.click(await within(metric).findByRole('button', { name: 'Show breakdowns' }))
  expect(await within(metric).findByRole('table', { name: 'Results of Order placed for Chrome' })).toBeTruthy()
  const details = screen.getByRole('region', { name: 'Details of the primary metric' })
  await user.click(await within(details).findByRole('button', { name: 'Day by day' }))
  expect(await within(details).findByText(/No day has a comparison yet/)).toBeTruthy()
  await user.click(within(details).getByRole('button', { name: 'Calculate all days' }))
  await vi.waitFor(() => expect(within(details).queryByText(/No day has a comparison yet/)).toBeNull())
})

test('makes a metric of a percentile only with a property', async () => {
  const { user } = renderApp(`${LIST}/2`)
  await user.click(await screen.findByRole('button', { name: 'Add primary metric' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Single-use metric' }))
  await user.click(await screen.findByRole('radio', { name: /^Percentile/ }))
  await user.click(screen.getByRole('button', { name: 'Save metric' }))
  expect(await screen.findByText('Choose the property to measure.')).toBeTruthy()
})

test('says what is wrong, plans from the results, and keeps new people out', async () => {
  const { user, world } = renderApp(`${LIST}/1`, (world) => {
    experiments(world).findings.push({ code: 'no_metric', severity: 'warning', title: 'Something is off', detail: 'Do this.' })
  })
  expect(await screen.findByText('Something is off')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Running time' }))
  const dialog = await screen.findByRole('dialog', { name: 'Running time' })
  expect(await within(dialog).findByText('~23,467 people')).toBeTruthy()
  expect(within(dialog).getByText('~101 days')).toBeTruthy()
  expect(within(dialog).getByText(/3,049 people have taken part/)).toBeTruthy()
  expect(sent(world, 'POST', `${API}calculate_running_time/`).at(-1)).toMatchObject({
    metric_type: 'funnel',
    minimum_detectable_effect: 30,
    number_of_variants: 2,
    baseline_stats: { number_of_samples: 1520 },
  })
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  await vi.waitFor(() =>
    expect(sent(world, 'PATCH', `${API}1/`)).toMatchObject([
      { running_time_calculation: { recommended_running_time: 101, recommended_sample_size: 23_467, exposure_estimate_config: { mode: 'automatic' } } },
    ]),
  )
  await user.click(screen.getByRole('button', { name: 'Actions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Freeze exposure' }))
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Freeze exposure' }))
  expect(await screen.findByText('Exposure frozen')).toBeTruthy()
})

test('moves the start date after asking', async () => {
  const { user, world } = renderApp(`${LIST}/1`)
  await user.click(await screen.findByRole('button', { name: /^Change the start date/ }))
  const dialog = await screen.findByRole('dialog', { name: 'Move the start date?' })
  const time = within(dialog).getByLabelText(/^Start date/)
  await user.clear(time)
  await user.type(time, '2026-12-05T08:00')
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  await vi.waitFor(() => expect(sent(world, 'PATCH', `${API}1/`)).toMatchObject([{ start_date: expect.stringMatching(/^2026-12-0[45]T/) as unknown }]))
})

test('makes a holdout', async () => {
  const { user, world } = renderApp(`${LIST}?tab=holdouts`)
  await user.click(await screen.findByRole('button', { name: 'New holdout' }))
  await user.type(await screen.findByLabelText('Name'), 'Winter')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('cell', { name: 'Winter' })).toBeTruthy()
  expect(sent(world, 'POST', '/api/projects/1/experiment_holdouts/')).toEqual([
    { name: 'Winter', description: '', filters: [{ properties: [], rollout_percentage: 5 }] },
  ])
})

test('reads results as people mean them', () => {
  const metric: Metric = { kind: 'ExperimentMetric', metric_type: 'mean', source: { kind: 'EventsNode', event: 'x' } }
  const row: ComparedVariant = { key: 'a', number_of_samples: 10, sum: 5, sum_squares: 9, method: 'bayesian', significant: true, credible_interval: [0.1, 0.3] }
  expect(valueOf(metric, row)).toBe(0.5)
  expect(valueOf(metric, { ...row, number_of_samples: 0 })).toBeNull()
  expect(verdict(metric, row)).toBe('better')
  expect(verdict({ ...metric, goal: 'decrease' }, row)).toBe('worse')
  expect(verdict(metric, { ...row, significant: false })).toBeNull()
  expect(valueOf({ ...metric, metric_type: 'quantile', quantile: 0.9 }, { ...row, quantile_grid: [301, 1, 2] })).toBe(301)
  expect(sizingOf(metric)).toBe('mean_count')
  expect(sizingOf({ ...metric, threshold: 2 })).toBe('funnel')
})

test('divides people between variants', () => {
  const three = split([1, 2, 3].map((key) => ({ key: `v${key}`, rollout_percentage: 0 })))
  expect(three.map((variant) => variant.rollout_percentage)).toEqual([34, 33, 33])
  expect(variantsProblem(three)).toBeNull()
  expect(variantsProblem([...three, ...three])).toMatch(/same key/)
  expect(variantsProblem(withShare(three, 0, 20))).toBe('Percentage splits must sum to 100 (currently 86).')
  // Of two, the other one gets the rest.
  expect(withShare(three.slice(0, 2), 0, 20).map((variant) => variant.rollout_percentage)).toEqual([20, 80])
})

test('counts the days that are left', () => {
  const now = Date.parse('2026-12-20T12:00:00Z')
  const running = { start_date: '2026-12-10T12:00:00Z', end_date: null }
  expect(daysRun(running, now)).toBe(10)
  expect(daysRun({ start_date: null, end_date: null }, now)).toBeNull()
  expect(daysLeft({ ...running, running_time_calculation: { recommended_running_time: 14 } }, now)).toBe(4)
  expect(daysLeft({ ...running, running_time_calculation: { recommended_running_time: 7 } }, now)).toBe(0)
  expect(daysLeft({ ...running, running_time_calculation: {} }, now)).toBeNull()
})

test('keeps the metrics of a section in their order', () => {
  const metric = (uuid: string): Metric => ({ kind: 'ExperimentMetric', metric_type: 'funnel', uuid, series: [] })
  const link = { id: 90, saved_metric: 9, name: 'Shared', metadata: { type: 'primary' as const }, query: metric('c') }
  const experiment = {
    metrics: [metric('a'), metric('b')],
    metrics_secondary: [],
    saved_metrics: [link],
    primary_metrics_ordered_uuids: ['c', 'b'],
    secondary_metrics_ordered_uuids: null,
  } as unknown as Experiment
  const list = placedMetrics(experiment, 'primary')
  expect(list.map(({ uuid }) => uuid)).toEqual(['c', 'b', 'a'])
  expect(orderChange('primary', moved(list, 0, 2))).toEqual({ primary_metrics_ordered_uuids: ['b', 'a', 'c'] })
  const [shared, own] = list
  if (!shared || !own) throw new Error('Two are missing.')
  expect(toOtherSection(experiment, own)).toEqual({
    metrics: [metric('a')],
    metrics_secondary: [metric('b')],
    primary_metrics_ordered_uuids: ['c', 'a'],
    secondary_metrics_ordered_uuids: ['b'],
  })
  expect(toOtherSection(experiment, shared)).toMatchObject({ saved_metrics_ids: [{ id: 9, metadata: { type: 'secondary' } }] })
  expect(without(experiment, shared)).toEqual({ saved_metrics_ids: [] })
})

test('says that a metric of an older version cannot be calculated, and replaces it', async () => {
  const old: OldMetric = {
    kind: 'ExperimentTrendsQuery',
    uuid: 'old-1',
    count_query: { series: [{ kind: 'EventsNode', event: 'signed up' }] },
  }
  const { user, world } = renderApp(`${LIST}/1`, (state) => {
    const [item] = experiments(state).items
    if (!item) return
    item.metrics = [...item.metrics, old]
    item.saved_metrics = [{ id: 9, saved_metric: 5, name: 'Old revenue', metadata: { type: 'secondary' }, query: { ...old, uuid: 'old-2' } }]
  })
  const metric = await screen.findByRole('rowgroup', { name: 'signed up' })
  expect(within(metric).getByRole('status').textContent).toMatch(/older version of PostHog and cannot be calculated here/)
  expect(within(screen.getByRole('rowgroup', { name: 'Old revenue' })).getByText(/list of shared metrics/)).toBeTruthy()
  await user.click(within(metric).getByRole('button', { name: 'Replace signed up' }))
  const dialog = await screen.findByRole('dialog', { name: 'Replace metric' })
  await user.click(within(dialog).getByRole('button', { name: 'Save metric' }))
  await vi.waitFor(() => {
    expect(sent(world, 'PATCH', `${API}1/`)).toMatchObject([
      { metrics: [{ uuid: 'm-1' }, { kind: 'ExperimentMetric', metric_type: 'mean', uuid: 'old-1', source: { kind: 'EventsNode', event: 'signed up' } }] },
    ])
  })
})

test('says that a metric was converted, until it counts something else', async () => {
  const { user, world } = renderApp(`${LIST}/1`, (state) => {
    const metric = experiments(state).items[0]?.metrics[0]
    if (metric?.kind === 'ExperimentMetric') metric.converted_from = { kind: 'ExperimentFunnelsQuery' }
  })
  const save = async (change: (dialog: HTMLElement) => Promise<void>) => {
    await user.click(await screen.findByRole('button', { name: /^Edit (Order placed|Sales)$/ }))
    const dialog = await screen.findByRole('dialog', { name: 'Edit metric' })
    await change(dialog)
    await user.click(within(dialog).getByRole('button', { name: 'Save metric' }))
    await vi.waitFor(() => {
      expect(screen.queryByRole('dialog')).toBeNull()
    })
  }
  expect(await screen.findByText(/before of those who did the first step/)).toBeTruthy()
  await save(async (dialog) => {
    const name = within(dialog).getByLabelText('Name')
    await user.clear(name)
    await user.type(name, 'Sales')
  })
  expect(await screen.findByText(/Converted from an older kind/)).toBeTruthy()
  await save(async (dialog) => {
    await user.click(within(dialog).getByRole('combobox', { name: 'Order of the steps' }))
    await user.click(await screen.findByRole('option', { name: /any order/i }))
  })
  expect(screen.queryByText(/Converted from an older kind/)).toBeNull()
  const saved = sent(world, 'PATCH', `${API}1/`) as { metrics: Metric[] }[]
  expect(saved.map(({ metrics }) => 'converted_from' in (metrics[0] ?? {}))).toEqual([true, false])
})

test('a refresh takes away warnings that are over', async () => {
  const { user, world } = renderApp(`${LIST}/1`, (world) => {
    experiments(world).findings.push({ code: 'metric_event_not_ingested', severity: 'warning', title: 'Metrics use events that never arrived', detail: 'None yet.' })
  })
  expect(await screen.findByText('Metrics use events that never arrived')).toBeTruthy()
  experiments(world).findings.length = 0
  await user.click(await screen.findByRole('button', { name: /^Refreshed/ }))
  await vi.waitFor(() => expect(screen.queryByText('Metrics use events that never arrived')).toBeNull())
})
