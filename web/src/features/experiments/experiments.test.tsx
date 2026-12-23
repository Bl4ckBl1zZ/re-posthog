import { screen, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import type { ComparedVariant, Metric, OldMetric } from './api'
import { experiments } from './mock'
import { sizingOf } from './planning'
import { valueOf, verdict } from './results'
import { split, variantsProblem } from './variants-editor'

const LIST = '/project/1/experiments'
const API = '/api/projects/1/experiments/'

test('lists experiments, and finds them by status', async () => {
  const { user } = renderApp(LIST)
  expect(await screen.findByRole('link', { name: /^Green button/ })).toBeTruthy()
  expect(screen.queryByRole('link', { name: /^Old banner/ })).toBeNull()
  await user.click(screen.getByRole('combobox', { name: 'Status' }))
  await user.click(await screen.findByRole('option', { name: 'Draft' }))
  expect(await screen.findByRole('link', { name: /^Short form/ })).toBeTruthy()
  expect(screen.queryByRole('link', { name: /^Green button/ })).toBeNull()
  await user.click(screen.getByRole('tab', { name: 'Archived' }))
  expect(await screen.findByRole('link', { name: /^Old banner/ })).toBeTruthy()
})

test('makes a draft and launches it', async () => {
  const { user, world } = renderApp(`${LIST}/new`)
  await user.type(await screen.findByLabelText('Name'), 'Big Text!')
  await user.click(screen.getByRole('button', { name: 'Add variant' }))
  await user.click(screen.getByRole('button', { name: 'Create draft' }))
  await screen.findByRole('heading', { name: 'Big Text!' })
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
    },
  ])
  await user.click(screen.getByRole('button', { name: 'Launch' }))
  await user.click(await screen.findByRole('button', { name: 'Launch experiment' }))
  expect(await screen.findByText('Running')).toBeTruthy()
})

test('shows an error of the server, and shares that do not fit', async () => {
  const { user, world } = renderApp(`${LIST}/new`)
  await user.type(await screen.findByLabelText('Name'), 'taken')
  const share = screen.getByLabelText('Share of variant 1 in percent')
  await user.clear(share)
  await user.type(share, '20')
  await user.click(screen.getByRole('button', { name: 'Create draft' }))
  expect(await screen.findByText(/add up to 100%, not 70%/)).toBeTruthy()
  expect(sent(world, 'POST', API)).toEqual([])
  await user.clear(share)
  await user.type(share, '50')
  await user.click(screen.getByRole('button', { name: 'Create draft' }))
  expect(await screen.findByText(/at least 2 variants/)).toBeTruthy()
})

test('shows results, and why there are none', async () => {
  renderApp(`${LIST}/1`)
  const good = await screen.findByRole('region', { name: 'Order placed' })
  expect(await within(good).findByText('Better')).toBeTruthy()
  expect(within(good).getByText('11.97%')).toBeTruthy()
  expect(within(good).getByText('99.36%')).toBeTruthy()
  expect(within(good).getByText('+21%')).toBeTruthy()
  const open = screen.getByRole('region', { name: 'amount of order placed' })
  expect(await within(open).findByText(/fewer than 5 people did it/)).toBeTruthy()
  expect(await screen.findByText(/4 saw several variants/)).toBeTruthy()
})

test('adds a metric of its own and a shared one', async () => {
  const { user, world } = renderApp(`${LIST}/2`)
  await user.click(await screen.findByRole('button', { name: 'Add to goal metrics' }))
  await user.click(await screen.findByRole('menuitem', { name: 'New metric' }))
  await user.type(await screen.findByLabelText('Name'), 'Any event')
  await user.click(screen.getByRole('button', { name: 'Save metric' }))
  expect(await screen.findByRole('region', { name: 'Any event' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Add to secondary metrics' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Revenue' }))
  expect(await screen.findByRole('region', { name: 'Revenue' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}2/`)).toMatchObject([
    { metrics: [{ kind: 'ExperimentMetric', metric_type: 'funnel', name: 'Any event' }], version: 0 },
    { saved_metrics_ids: [{ id: 5, metadata: { type: 'secondary' } }], version: 1 },
  ])
})

test('ships a variant with a conclusion', async () => {
  const { user, world } = renderApp(`${LIST}/1`)
  await user.click(await screen.findByRole('button', { name: 'Ship a variant' }))
  const dialog = await screen.findByRole('dialog', { name: 'Ship a variant' })
  await user.click(within(dialog).getByRole('combobox', { name: 'Conclusion' }))
  await user.click(await screen.findByRole('option', { name: 'Won' }))
  await user.click(within(dialog).getByRole('checkbox'))
  await user.click(within(dialog).getByRole('button', { name: 'Ship variant' }))
  expect(await screen.findByText('Variant shipped')).toBeTruthy()
  expect(sent(world, 'POST', `${API}1/ship_variant/`)).toEqual([
    { variant_key: 'test', release_to_everyone: true, conclusion: 'won', conclusion_comment: '' },
  ])
})

test('settings send only what changed, and a conflict is shown', async () => {
  const { user, world } = renderApp(`${LIST}/1`)
  await user.click(await screen.findByRole('button', { name: 'Settings' }))
  await user.click(await screen.findByRole('combobox', { name: 'Statistics' }))
  await user.click(await screen.findByRole('option', { name: /Frequentist/ }))
  const item = experiments(world).items[0]
  if (item) item.version = 9
  await user.click(screen.getByRole('button', { name: 'Save settings' }))
  expect(await screen.findByText(/changed since you started/)).toBeTruthy()
  const [change, ...more] = sent(world, 'PATCH', `${API}1/`)
  // What was loaded is there too, so that the server can merge both changes.
  expect(change).toEqual({
    stats_config: { method: 'frequentist' },
    version: 3,
    allow_unknown_events: true,
    original_experiment: expect.objectContaining({ id: 1, stats_config: { method: 'bayesian' }, saved_metrics_ids: [] }) as unknown,
  })
  expect(more).toEqual([])
})

test('divides the result, and shows it day by day', async () => {
  const { user } = renderApp(`${LIST}/1`, (world) => {
    const metric = experiments(world).items[0]?.metrics[0]
    if (metric?.kind === 'ExperimentMetric') metric.breakdownFilter = { breakdowns: [{ type: 'event', property: '$browser' }] }
  })
  const metric = await screen.findByRole('region', { name: 'Order placed' })
  expect(await within(metric).findByRole('table', { name: 'Results of Order placed for Chrome' })).toBeTruthy()
  await user.click(within(metric).getByRole('button', { name: 'Day by day' }))
  expect(await within(metric).findByText(/No day has a comparison yet/)).toBeTruthy()
  await user.click(within(metric).getByRole('button', { name: 'Calculate all days' }))
  expect(await within(metric).findByRole('button', { name: 'Hide days' })).toBeTruthy()
  await vi.waitFor(() => expect(within(metric).queryByText(/No day has a comparison yet/)).toBeNull())
})

test('makes a metric of a percentile, for parts of the people', async () => {
  const { user } = renderApp(`${LIST}/2`)
  await user.click(await screen.findByRole('button', { name: 'Add to goal metrics' }))
  await user.click(await screen.findByRole('menuitem', { name: 'New metric' }))
  await user.click(await screen.findByRole('combobox', { name: 'Type' }))
  await user.click(await screen.findByRole('option', { name: /^Percentile/ }))
  await user.click(screen.getByRole('button', { name: 'Save metric' }))
  expect(await screen.findByText('Choose the property to measure.')).toBeTruthy()
})

test('says what is wrong, plans, and keeps new people out', async () => {
  const { user, world } = renderApp(`${LIST}/1`, (world) => {
    experiments(world).findings.push({ code: 'no_metric', severity: 'warning', title: 'Something is off', detail: 'Do this.' })
  })
  expect(await screen.findByText('Something is off')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Estimate' }))
  expect(await screen.findByText(/About 23,467 people in all variants together, which takes 101 days\. 3,049 have taken part/)).toBeTruthy()
  expect(sent(world, 'POST', `${API}calculate_running_time/`)).toMatchObject([
    { metric_type: 'funnel', minimum_detectable_effect: 10, number_of_variants: 2, baseline_stats: { number_of_samples: 1520 } },
  ])
  await user.click(screen.getByRole('button', { name: 'More actions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Let nobody new in' }))
  await user.click(await screen.findByRole('button', { name: 'Freeze experiment' }))
  expect(await screen.findByText('Frozen')).toBeTruthy()
})

test('makes a holdout', async () => {
  const { user, world } = renderApp(`${LIST}?tab=holdouts`)
  await user.click(await screen.findByRole('button', { name: 'New holdout' }))
  await user.type(await screen.findByLabelText('Name'), 'Winter')
  await user.click(screen.getByRole('button', { name: 'Save holdout' }))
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
  const three = split([1, 2, 3].map((key) => ({ key: `v${key}`, rollout_percentage: 0 })))
  expect(three.map((variant) => variant.rollout_percentage)).toEqual([34, 33, 33])
  expect(variantsProblem([...three, ...three])).toMatch(/same key/)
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
    item.saved_metrics = [{ id: 9, saved_metric: 5, name: 'Old revenue', metadata: { type: 'secondary' }, query: old }]
  })
  const metric = await screen.findByRole('region', { name: 'signed up' })
  expect(within(metric).getByRole('status').textContent).toMatch(/older version of PostHog and cannot be calculated here/)
  expect(within(screen.getByRole('region', { name: 'Old revenue' })).getByText(/list of shared metrics/)).toBeTruthy()
  await user.click(within(metric).getByRole('button', { name: 'More for signed up' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Replace' }))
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
    await user.click(await screen.findByRole('button', { name: /^More for (Order placed|Sales)$/ }))
    await user.click(await screen.findByRole('menuitem', { name: 'Edit' }))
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
