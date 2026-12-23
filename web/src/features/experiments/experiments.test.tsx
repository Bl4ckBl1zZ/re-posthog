import { screen, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import type { ComparedVariant, Metric } from './api'
import { experiments } from './mock'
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
  expect(sent(world, 'PATCH', `${API}1/`)).toEqual([
    { stats_config: { method: 'frequentist' }, version: 3, allow_unknown_events: true },
  ])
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
  const three = split([1, 2, 3].map((key) => ({ key: `v${key}`, rollout_percentage: 0 })))
  expect(three.map((variant) => variant.rollout_percentage)).toEqual([34, 33, 33])
  expect(variantsProblem([...three, ...three])).toMatch(/same key/)
})
