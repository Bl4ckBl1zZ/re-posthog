import { act, screen, waitFor } from '@testing-library/react'
import { expect, test } from 'vitest'

import { LEVELS } from '@/features/auth/api'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { chooseInSubmenu } from '@/testing/submenu'
import { sent } from '@/testing/world'

type App = ReturnType<typeof renderApp>

const open = ({ router }: App, teamId: number, section: 'organization' | 'web-analytics' | 'server-keys') =>
  act(() => router.navigate({ to: `/project/$teamId/settings/${section}`, params: { teamId } }))
const nameBox = () => screen.findByLabelText<HTMLInputElement>('Name')

test('going back in history shows and saves the settings of the other organisation', async () => {
  const app = renderApp('/project/1/settings/organization', ({ organizations }) => {
    if (organizations[1]) organizations[1].membership_level = LEVELS.owner
  })
  expect((await nameBox()).value).toBe('Northwind')
  await open(app, 7, 'organization')
  await waitFor(async () => expect((await nameBox()).value).toBe('Side project'))
  await act(async () => {
    app.router.history.back()
    await Promise.resolve()
  })
  await waitFor(async () => expect((await nameBox()).value).toBe('Northwind'))
  await app.user.type(await nameBox(), ' Ltd')
  await app.user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Organisation settings saved')
  expect(app.world.organizations.map(({ name }) => name)).toEqual(['Northwind Ltd', 'Side project'])
})

test('what one environment knows is not shown for another', async () => {
  const app = renderApp('/project/1/settings/web-analytics')
  const urls = () => screen.findByRole('list', { name: 'Web addresses of your app' })
  expect((await urls()).textContent).toContain('https://shop.example.com')
  await open(app, 3, 'web-analytics')
  await waitFor(async () => expect((await urls()).textContent).toContain('https://app3.example.com'))

  await open(app, 1, 'server-keys')
  await app.user.click(await screen.findByRole('button', { name: 'Create project secret API key' }))
  await app.user.type(await screen.findByLabelText('Label'), 'Checkout')
  await app.user.click(screen.getByRole('combobox', { name: 'Preset' }))
  await app.user.click(await screen.findByRole('option', { name: 'Local feature flag evaluation' }))
  await app.user.click(screen.getByRole('button', { name: 'Create key' }))
  await app.user.click(await screen.findByRole('button', { name: 'I have copied it' }))
  expect(await screen.findByText('Checkout')).toBeTruthy()
  await open(app, 3, 'server-keys')
  expect(await screen.findByText(/^No .*keys yet$/)).toBeTruthy()
})

test('what was typed on a page does not follow into another project', async () => {
  const { router, user } = renderApp('/project/7/activity/live')
  await user.type(await screen.findByLabelText('Distinct ID'), 'person-of-7')
  await waitFor(() => expect(router.state.location.href).toContain('person-of-7'))
  await act(() => router.navigate({ to: '/project/$teamId/activity/live', params: { teamId: 1 }, search: {} }))
  await waitFor(() => expect(screen.getByLabelText<HTMLInputElement>('Distinct ID').value).toBe(''))
  expect(router.state.location.href).toBe('/project/1/activity/live')
})

test('pointing at a link changes nothing on the server', async () => {
  const { router, world } = renderApp('/project/1/dashboard')
  await screen.findByRole('heading', { level: 1, name: 'Dashboards' })
  // The person has changed the organisation in the meantime, in another tab.
  world.requests = []
  await act(async () => {
    await router.preloadRoute({ to: '/project/$teamId/insights', params: { teamId: 7 } })
    await router.preloadRoute({ to: '/project/$teamId/insights', params: { teamId: 2 } })
  })
  expect(sent(world, 'PATCH', '/api/users/@me/')).toEqual([])
  expect(world.teamId).toBe(1)
  // And following it still works.
  await act(() => router.navigate({ to: '/project/$teamId/insights', params: { teamId: 7 } }))
  await screen.findByRole('heading', { level: 1, name: 'Insights' })
  expect(world.teamId).toBe(7)
})

test.each([
  [403, 'permission_denied', 'Not from this network.'],
  [429, 'throttled', 'Too many requests.'],
  [500, 'error', 'A server error occurred.'],
])('answer %i while switching says what happened', async (status, code, detail) => {
  const app = renderApp('/project/1/dashboard')
  await screen.findByRole('heading', { level: 1, name: 'Dashboards' })
  app.world.intercept = ({ method }) => (method === 'PATCH' ? fail(status, code, detail) : undefined)
  await act(() => app.router.navigate({ to: '/project/$teamId/insights', params: { teamId: 2 } }))
  expect((await screen.findByRole('alert')).textContent).toContain(detail)
  expect(screen.queryByText('Page not found')).toBeNull()
  app.world.intercept = null
  await app.user.click(screen.getByRole('button', { name: 'Try again' }))
  await screen.findByRole('heading', { level: 1, name: 'Insights' })
})

test('an unknown address in a project keeps the navigation', async () => {
  renderApp('/project/1/nowhere')
  expect(await screen.findByText('Page not found')).toBeTruthy()
  expect(screen.getByRole('navigation', { name: 'Main' })).toBeTruthy()
})

test.each([
  ['/settings/user-api-keys', '/project/1/settings/api-keys'],
  ['/project/1/settings/organization-members', '/project/1/settings/members'],
  ['/organization/members', '/project/1/settings/members'],
  ['/project/1/me/settings', '/project/1/settings/account'],
  ['/insights?a=1', '/project/1/insights?a=1'],
])('the PostHog address %s still works', async (path, target) => {
  const { router } = renderApp(path)
  await waitFor(() => expect(router.state.location.href).toBe(target))
  await screen.findByRole('navigation', { name: 'Main' })
})

test('the project switcher finds projects by name', async () => {
  const { user, router } = renderApp('/project/1/insights', ({ organizations: [first] }) => {
    if (!first) return
    for (let id = 100; id < 160; id++) {
      const team = { id, project_id: id, name: 'Default', api_token: `phc_${id}`, timezone: 'UTC', test_account_filters_default_checked: false }
      first.projects.push({ id, name: `Project number ${id}`, is_private: false, effective_membership_level: 15, environments: [team] })
      first.teams.push(team)
    }
  })
  // One is in the bar for phones, which styles hide.
  await user.click((await screen.findAllByRole('button', { name: /Change project/ }))[0]!)
  await user.click(await screen.findByRole('menuitem', { name: 'Web shop' }))
  await chooseInSubmenu('All 62 projects')
  await screen.findByRole('combobox', { name: 'Search projects' })
  await user.keyboard('number 142')
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(1))
  await user.keyboard('{Enter}')
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/142/insights'))
})

test('someone without a project in one organisation can go to another', async () => {
  const { user, router } = renderApp('/', (world) => {
    const [first] = world.organizations
    if (first) Object.assign(first, { membership_level: LEVELS.member, teams: [], projects: [] })
    world.teamId = null
  })
  await screen.findByText('No project yet')
  await user.click(screen.getByRole('combobox', { name: /another organisation/ }))
  await user.click(await screen.findByRole('option', { name: 'Side project' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/7/home'))
})
