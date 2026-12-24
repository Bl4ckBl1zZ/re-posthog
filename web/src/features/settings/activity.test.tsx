import { screen, waitFor, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { discussions } from '@/features/discussion/mock'
import { renderApp } from '@/testing/render'
import { setLevel } from '@/testing/world'

const PAGE = '/project/1/settings/activity'
type User = ReturnType<typeof renderApp>['user']
/** Entries only: one with several changes has a list of its own. */
const rows = async () => {
  const list = await screen.findByRole('list', { name: 'Activity' })
  return within(list).getAllByRole('listitem').filter((item) => item.parentElement === list)
}
const choose = async (user: User, box: string, option: string | RegExp) => {
  await user.click(await screen.findByRole('combobox', { name: box }))
  await user.click(await screen.findByRole('option', { name: option }))
  await user.keyboard('{Escape}')
}

test('activity comes in pages, and opens to the old and the new value', async () => {
  const { user, world } = renderApp(PAGE)
  expect(await rows()).toHaveLength(50)
  const [first] = await rows()
  if (!first) throw new Error('There is no entry')
  expect(first.textContent).toMatch(/Kim Sample changed timezone from “UTC” to “Europe\/Berlin” on project settings Production/)
  await user.click(within(first).getByRole('button', { name: 'Expand activity details' }))
  const diff = within(first).getByRole('group', { name: 'Old and new value' })
  expect(diff.textContent).toMatch(/removed: UTC.*added: Europe\/Berlin/)
  await user.click(within(first).getByRole('tab', { name: 'Raw' }))
  expect(within(first).getByRole('region', { name: 'Raw entry' }).textContent).toContain('"scope": "Team"')
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  await waitFor(async () => expect(await rows()).toHaveLength(discussions(world).activity.length))
  expect(screen.getByText('No more results')).toBeTruthy()
})

test('filters are in the address, and are cleared together', async () => {
  const { user, router } = renderApp(PAGE)
  await rows()
  await choose(user, 'Scope', 'Feature flag')
  await waitFor(async () => expect(await rows()).toHaveLength(2))
  expect(router.state.location.search).toMatchObject({ scope: 'FeatureFlag' })
  await user.click(screen.getByRole('button', { name: /More filters/ }))
  await choose(user, 'Is system activity?', 'Yes')
  await waitFor(async () => expect(await rows()).toHaveLength(1))
  expect((await rows())[0]?.textContent).toMatch(/^.*The server changed active on feature flag old-banner/)
  await user.type(screen.getByRole('searchbox', { name: 'Search' }), 'nothing like this')
  expect(await screen.findByText('No activity fits your filters')).toBeTruthy()
  const [clear] = screen.getAllByRole('button', { name: 'Clear all' })
  if (clear) await user.click(clear)
  await waitFor(async () => expect(await rows()).toHaveLength(50))
  expect(router.state.location.search).toEqual({})
})

test('administrators see the whole organisation, with the project of each entry', async () => {
  const { user, router, world } = renderApp(PAGE)
  await user.click(await screen.findByRole('radio', { name: 'Organisation' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ view: 'organization' }))
  expect(await screen.findByRole('combobox', { name: 'Project' })).toBeTruthy()
  await waitFor(async () => expect((await rows())[0]?.textContent).toContain('Web shop'))
  expect(world.requests.some(({ path }) => path === `/api/organizations/${world.organizationId}/activity_log/`)).toBe(true)
})

test('members see the project, but not the organisation', async () => {
  renderApp(`${PAGE}?view=organization`, (world) => setLevel(world, 1))
  await rows()
  expect(screen.queryByRole('radio', { name: 'Organisation' })).toBeNull()
})

test('is saved as an Excel file, with the filters of the page', async () => {
  const saved: Blob[] = []
  // The fake browser would leave the page.
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined)
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    saved.push(blob as Blob)
    return 'blob:x'
  })
  const { user, world } = renderApp(`${PAGE}?scope=FeatureFlag`)
  await rows()
  await user.click(screen.getByRole('button', { name: 'Export' }))
  await user.click(await screen.findByRole('menuitem', { name: 'XLSX' }))
  await waitFor(() => expect(saved).toHaveLength(1))
  const text = await saved[0]?.text()
  expect(text).toContain('<t xml:space="preserve">Activity</t>')
  expect(text).toContain('old-banner')
  expect(world.requests.find(({ path }) => path.endsWith('/activity_log/export/'))?.query).toContain('scope=FeatureFlag')
})
