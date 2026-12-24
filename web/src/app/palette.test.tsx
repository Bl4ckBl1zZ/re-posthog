import { screen, waitFor, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { shell } from '@/features/shell/mock'
import { renderApp } from '@/testing/render'
import type { World } from '@/testing/world'

async function open(path = '/project/1/annotations', prepare?: (world: World) => void) {
  const app = renderApp(path, prepare)
  await screen.findAllByRole('navigation', { name: 'Main' })
  await app.user.keyboard('{Control>}k{/Control}')
  const box = await screen.findByRole('combobox', { name: /^Search insights/ })
  return { ...app, box }
}
const options = () => screen.getAllByRole('option').map(({ textContent }) => textContent)
const group = (name: string) => within(screen.getByRole('group', { name }))

test('opens with what was used last, starred things and pages', async () => {
  await open(undefined, (world) => {
    const state = shell(world)
    state.recent = [{ type: 'insight', ref: 'abc123', name: 'Sign-ups', href: 'insights/abc123', viewed_at: '2026-12-20T09:00:00Z' }]
    state.starred = [{ id: 1, type: 'dashboard', ref: '1', name: 'Shop overview', href: 'dashboard/1' }]
  })
  await waitFor(() => expect(group('Recents').getByRole('option', { name: /Sign-ups/ })).toBeTruthy())
  expect(group('Starred').getByRole('option', { name: /Shop overview/ })).toBeTruthy()
  expect(group('Go to').getByRole('option', { name: 'Cohorts' })).toBeTruthy()
})

test('a hit is a link, which also opens in a new tab', async () => {
  const openTab = vi.spyOn(window, 'open').mockReturnValue(null)
  const { user, box, router } = await open()
  await user.type(box, 'market')
  const hit = await screen.findByRole('option', { name: 'Marketing' })
  expect(hit.getAttribute('href')).toBe('/project/1/dashboard/2')
  await user.keyboard('{Control>}{Enter}{/Control}')
  expect(openTab).toHaveBeenCalledWith('/project/1/dashboard/2', '_blank', 'noopener')
  // The palette and the page stay.
  expect(screen.getByRole('option', { name: 'Marketing' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/annotations')
  await user.keyboard('{Enter}')
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/dashboard/2'))
  expect(openTab).toHaveBeenCalledTimes(1)
  openTab.mockRestore()
})

test('finds persons, and only them when asked to', async () => {
  const { user, box, world } = await open()
  await user.type(box, 'is:person example')
  await waitFor(() => expect(world.requests.some(({ path, query }) => path === '/api/projects/1/persons/' && query.includes('search=example'))).toBe(true))
  expect(world.requests.filter(({ path }) => path === '/api/projects/1/search/')).toEqual([])
  await waitFor(() => expect(group('Persons').getAllByRole('option').length).toBeGreaterThan(0))
  expect(screen.queryByRole('group', { name: 'Go to' })).toBeNull()
})

test('filters go to the server, and a suggestion completes them', async () => {
  const { user, box, world } = await open()
  await user.type(box, 'is:dash')
  await user.click(await screen.findByRole('option', { name: /is:dashboard/ }))
  await waitFor(() => expect((box as HTMLInputElement).value).toBe('is:dashboard '))
  await user.type(box, 'createdBy:me shop')
  await screen.findByRole('option', { name: 'Shop overview' })
  const asked = world.requests.filter(({ path }) => path === '/api/projects/1/search/').at(-1)
  expect(Object.fromEntries(new URLSearchParams(asked?.query))).toMatchObject({ q: 'shop', entities: 'dashboard', created_by: 'me' })
  expect(screen.getByRole('option', { name: 'View all dashboards' }).getAttribute('href')).toBe('/project/1/dashboard?search=shop')
})

test('a single setting is found by its title', async () => {
  const { user, box, router } = await open()
  await user.type(box, 'time zone')
  await user.click(await screen.findByRole('option', { name: /^Date & time/ }))
  await waitFor(() => expect(router.state.location.href).toBe('/project/1/settings/project#date-and-time'))
})

test('everything new can be made from here, and one can log out', async () => {
  const { user, box } = await open()
  await user.type(box, 'new ')
  await waitFor(() => expect(options().some((text) => text?.startsWith('New funnel insight'))).toBe(true))
  for (const name of ['New dashboard', 'New feature flag', 'New collection', 'New batch export', 'New annotation', 'New early access feature', 'New insight', 'New survey']) {
    expect(screen.getAllByRole('option', { name })).toHaveLength(1)
  }
  await user.clear(box)
  await user.type(box, 'log out')
  expect(await screen.findByRole('option', { name: 'Log out' })).toBeTruthy()
})

test('the open list keeps its filters when it is chosen again', async () => {
  const { user, box, router } = await open('/project/1/cohorts?search=shop')
  const visited: string[] = []
  router.history.subscribe(() => visited.push(router.history.location.href))
  await user.type(box, 'cohorts')
  await user.click(await screen.findByRole('option', { name: 'Cohorts' }))
  await waitFor(() => expect(visited).toEqual(['/project/1/cohorts', '/project/1/cohorts?search=shop']))
})

test('another project opens at the same page', async () => {
  const { user, box, router } = await open('/project/1/cohorts')
  await user.type(box, 'mobile app')
  await user.click(await screen.findByRole('option', { name: 'Mobile app' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/2/cohorts'))
})
