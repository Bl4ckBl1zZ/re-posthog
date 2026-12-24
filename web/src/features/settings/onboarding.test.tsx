import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

import { starting } from './mock'

const PROJECT = '/api/environments/2/'
const PAGE = '/project/2/onboarding'

test('a new project is set up step by step', async () => {
  const { user, world, router } = renderApp(PAGE)
  await screen.findByRole('heading', { level: 1, name: 'Which products would you like to use?' })
  expect(screen.getByRole('button', { name: 'Get started' }).getAttribute('aria-disabled')).toBe('true')
  await user.click(screen.getByRole('button', { name: /^Product analytics/ }))
  await user.click(screen.getByRole('button', { name: /^Session replay/ }))
  await user.click(screen.getByRole('combobox', { name: 'Start with' }))
  await user.click(await screen.findByRole('option', { name: 'Session replay' }))
  await user.click(screen.getByRole('button', { name: 'Go' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT)).toEqual([{ settings: { onboarding_products: ['session_replay', 'product_analytics'] } }]))

  await screen.findByRole('heading', { level: 1, name: 'Install' })
  expect(await screen.findByText('Waiting for the first event')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Skip for now' }))
  await screen.findByRole('heading', { level: 1, name: 'Set up your configuration' })
  // The product to start with comes first.
  const isNews = (heading: Element) => heading.closest('[aria-label=Notifications]') !== null
  expect(screen.getAllByRole('heading', { level: 2 }).filter((heading) => !isNews(heading)).map(({ textContent }) => textContent)).toEqual(['Session replay', 'Product analytics'])
  await user.click(screen.getByRole('switch', { name: 'Record user sessions' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({ session_recording_opt_in: true }))
  await user.click(screen.getByRole('button', { name: 'Next' }))
  await screen.findByRole('heading', { level: 1, name: 'Invite teammates' })
  expect(router.state.location.search).toEqual({ step: 'invite' })
  await user.click(screen.getByRole('button', { name: 'Next' }))
  await screen.findByRole('heading', { level: 1, name: 'Ready to go' })
  await user.click(screen.getByRole('link', { name: 'Finish' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({ settings: { onboarding_done: true } }))
  expect(router.state.location.pathname).toBe('/project/2/home')
})

test('what is left to do is ticked off, skipped and taken back', async () => {
  const { user, world } = renderApp(`${PAGE}?step=finish`, (start) => {
    starting(start).environment = { settings: { onboarding_products: ['surveys'], surveys_opt_in: true } }
  })
  const list = within(await screen.findByRole('list', { name: 'Quick start' }))
  // The project shows this one by itself.
  expect(list.getByRole('link', { name: /Turn surveys on/ }).textContent).toContain('Done.')
  expect(list.queryByRole('button', { name: 'Take back Turn surveys on' })).toBeNull()
  await user.click(list.getByRole('button', { name: 'Skip Create your first survey' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({ settings: { onboarding_tasks: { create_survey: 'skipped' } } }))
  await user.click(await list.findByRole('button', { name: 'Take back Create your first survey' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({ settings: { onboarding_tasks: {} } }))
})

test('members cannot set up a project', async () => {
  renderApp(PAGE, (world) => setLevel(world, 1))
  expect(await screen.findByText(/Only administrators can set up this project/)).toBeTruthy()
  expect(screen.queryByRole('button', { name: /^Product analytics/ })).toBeNull()
})

test('a name that another project has is pointed out', async () => {
  const { user } = renderApp('/new-project')
  await user.type(await screen.findByLabelText('Name'), 'web shop')
  expect(await screen.findByText('Another project of the organisation has this name.')).toBeTruthy()
})
