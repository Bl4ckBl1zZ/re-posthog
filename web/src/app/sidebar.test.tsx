import { act, fireEvent, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { shell } from '@/features/shell/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { isCollapsed, showFolder } from './files-state'

const PAGE = '/project/1/annotations'
const main = async () => within(await screen.findByRole('navigation', { name: 'Main' }))
const starred = async () => within(await (await main()).findByRole('list', { name: 'Starred' }))
const linksOf = (list: Pick<typeof screen, 'getAllByRole'>) => list.getAllByRole('link').map(({ textContent }) => textContent)

const withStars = (world: World) => {
  shell(world).starred = [
    { id: 1, type: 'page', ref: 'sql', name: 'SQL', href: 'sql' },
    { id: 2, type: 'dashboard', ref: '2', name: 'Marketing', href: 'dashboard/2' },
    { id: 3, type: 'page', ref: 'dashboard', name: 'Dashboards', href: 'dashboard' },
  ]
}

test('a star puts a page on top, and takes it away again', async () => {
  const { user, world } = renderApp(PAGE)
  await user.click(await (await main()).findByRole('button', { name: 'Add Cohorts to starred' }))
  expect((await starred()).getByRole('link', { name: 'Cohorts' })).toBeTruthy()
  await waitFor(() =>
    expect(sent(world, 'POST', '/api/projects/1/starred/')).toEqual([{ type: 'page', ref: 'cohorts', name: 'Cohorts', href: 'cohorts' }]),
  )
  await waitFor(() => expect(shell(world).starred).toHaveLength(1))
  // Until the answer has come, it has no id by which it could be taken away.
  await waitFor(() => expect(world.requests.filter(({ method, path }) => method === 'GET' && path.endsWith('/starred/')).length).toBeGreaterThan(1))
  await user.click(await (await main()).findByRole('button', { name: 'Remove Cohorts from starred' }))
  await waitFor(() => expect(shell(world).starred).toEqual([]))
})

test('a star that cannot be saved goes away again', async () => {
  const { user, world } = renderApp(PAGE)
  const button = await (await main()).findByRole('button', { name: 'Add Cohorts to starred' })
  world.intercept = ({ method, path }) => (method === 'POST' && path.endsWith('/starred/') ? fail(500, 'error', 'Broken.') : undefined)
  await user.click(button)
  await screen.findByText('Your starred items could not be changed')
  await waitFor(async () => expect((await main()).queryByRole('list', { name: 'Starred' })).toBeNull())
})

test('the notice of the organisation stands above each page, and the quick start is not forced on old projects', async () => {
  renderApp(PAGE, ({ organizations: [first] }) => {
    if (first) first.member_notice = { message: 'Read our rules', action: { label: 'Open', url: 'https://example.com/rules' } }
  })
  const notice = within(await screen.findByRole('complementary', { name: 'Notice of the organisation' }))
  expect(notice.getByText('Read our rules')).toBeTruthy()
  expect(notice.getByRole('link', { name: 'Open' }).getAttribute('href')).toBe('https://example.com/rules')
  expect(await (await main()).findByRole('link', { name: 'Cohorts' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: /^Quick start/ })).toBeNull()
})

test('activity and persons have one entry each', async () => {
  renderApp('/project/1/persons')
  await screen.findByRole('heading', { level: 1, name: 'Persons' })
  const sidebar = await main()
  expect(sidebar.getAllByRole('link', { name: 'Activity' })).toHaveLength(1)
  for (const name of ['Events', 'Live events', 'Sessions', 'Groups']) expect(sidebar.queryByRole('link', { name })).toBeNull()
  // The page has tabs, of which one is called like the entry of the sidebar.
  expect(screen.getAllByRole('link', { name: 'Persons' })).toHaveLength(2)
  expect(sidebar.getByRole('link', { name: 'Persons' }).getAttribute('aria-current')).toBe('page')
})

test('three keys one after the other open SQL', async () => {
  const { user, router } = renderApp(PAGE)
  await main()
  await user.keyboard('sq')
  expect(router.state.location.pathname).toBe(PAGE)
  await user.keyboard('l')
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/sql'))
})

test('starred things are put in another order with the keyboard', async () => {
  const { user, world } = renderApp(PAGE, withStars)
  await waitFor(async () => expect(linksOf(await starred())).toEqual(['SQL', 'Marketing', 'Dashboards']))
  const link = (await starred()).getByRole('link', { name: 'SQL' })
  act(() => link.focus())
  await user.keyboard('{Alt>}{ArrowDown}{/Alt}')
  await waitFor(async () => expect(linksOf(await starred())).toEqual(['Marketing', 'SQL', 'Dashboards']))
  expect(sent(world, 'PATCH', '/api/projects/1/starred/')).toEqual([{ order: [2, 1, 3] }])
})

test('the menu of starred dashboards has the pinned ones, and a new one', async () => {
  const { user } = renderApp(PAGE, withStars)
  const row = (await starred()).getByRole('link', { name: 'Dashboards' })
  fireEvent.contextMenu(row)
  expect(await screen.findByRole('menuitem', { name: 'New dashboard' })).toBeTruthy()
  expect(screen.getByRole('menuitem', { name: 'Open in new tab' })).toBeTruthy()
  expect(screen.getByRole('menuitem', { name: 'Copy link' })).toBeTruthy()
  await user.click(screen.getByRole('menuitem', { name: 'Remove from starred' }))
  await waitFor(async () => expect(linksOf(await starred())).toEqual(['SQL', 'Marketing']))
})

test('only the starred thing itself is marked when it is open', async () => {
  renderApp('/project/1/dashboard/2', withStars)
  await screen.findByRole('heading', { level: 1, name: /Marketing/ })
  const list = await starred()
  expect(list.getByRole('link', { name: 'Marketing' }).getAttribute('aria-current')).toBe('page')
  expect(list.getByRole('link', { name: 'Dashboards' }).getAttribute('aria-current')).toBeNull()
})

test('all products can be closed, and the browser remembers it', async () => {
  const { user } = renderApp(PAGE)
  expect(await (await main()).findByRole('link', { name: 'Cohorts' })).toBeTruthy()
  await user.click((await main()).getByRole('button', { name: 'All products' }))
  expect((await main()).queryByRole('link', { name: 'Cohorts' })).toBeNull()
  expect(localStorage.getItem('shell.all.open')).toBe('false')
})

test('the sidebar closes to pictures and opens over the page for once', async () => {
  const { user } = renderApp(PAGE)
  await main()
  await user.keyboard('[[')
  await waitFor(() => expect(isCollapsed.get()).toBe(true))
  // The names are still there for screen readers.
  expect((await main()).getByRole('link', { name: 'Cohorts' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Files' }))
  expect(await screen.findByLabelText('Search files')).toBeTruthy()
  await user.keyboard('{Escape}')
  await waitFor(() => expect(screen.queryByRole('group', { name: 'Contents of the sidebar' })).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Open the sidebar' }))
  expect(isCollapsed.get()).toBe(false)
})

test('the edge makes the sidebar wider, and closes it when it is pulled in', async () => {
  const { user } = renderApp(PAGE)
  const edge = await screen.findByRole('separator', { name: 'Width of the sidebar' })
  edge.focus()
  await user.keyboard('{ArrowRight}')
  expect(edge.getAttribute('aria-valuenow')).toBe('231')
  await user.keyboard('{Enter}')
  expect(isCollapsed.get()).toBe(true)
})

test('home opens the page that this person has chosen', async () => {
  const { user, world } = renderApp(PAGE)
  await user.click(await (await main()).findByRole('button', { name: 'Customise sidebar' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Customise sidebar' }))
  await user.click(dialog.getByRole('combobox', { name: 'Home page' }))
  await user.click(await screen.findByRole('option', { name: /^Search/ }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', '/api/users/@me/').at(-1)).toMatchObject({ settings: { sidebar: { home: 'search' } } }),
  )
  await user.click(dialog.getByRole('button', { name: 'Close' }))
  const home = (await main()).getByRole('link', { name: 'Home' })
  expect(home.getAttribute('href')).toBe('/project/1/search')
  await user.click(home)
  await screen.findByRole('heading', { level: 1, name: 'Search in Web shop' })
})

test('the help menu leads to the keys', async () => {
  const { user } = renderApp(PAGE)
  await user.click(await (await main()).findByRole('button', { name: 'Help' }))
  await user.click(await screen.findByRole('menuitem', { name: /Keyboard shortcuts/ }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Keyboard shortcuts' }))
  expect(dialog.getByText('Change project')).toBeTruthy()
})

// --- Files ---------------------------------------------------------------------------

async function files(prepare?: (world: World) => void) {
  const app = renderApp(PAGE, prepare)
  await main()
  act(() => showFolder('Growth'))
  await (await main()).findByRole('link', { name: 'Shop overview' })
  return app
}
const menuOf = async (user: ReturnType<typeof renderApp>['user'], name: string) =>
  user.click((await main()).getByRole('button', { name: `Menu of ${name}` }))

test('files lie in folders, which open one by one', async () => {
  const { user } = await files()
  expect((await main()).queryByRole('link', { name: 'Sign-ups' })).toBeNull()
  await user.click((await main()).getByRole('button', { name: 'Launch' }))
  const link = await (await main()).findByRole('link', { name: 'Sign-ups' })
  expect(link.getAttribute('href')).toBe('/project/1/insights/abc123')
})

test('a file is moved to another folder, and back', async () => {
  const { user, world } = await files()
  await menuOf(user, 'Shop overview')
  await user.click(await screen.findByRole('menuitem', { name: 'Move to…' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Select a folder to move to' }))
  await user.click(await dialog.findByRole('radio', { name: 'Launch' }))
  await user.click(dialog.getByRole('button', { name: 'Move to Launch' }))
  await screen.findByText('1 item moved to Launch')
  const place = () => shell(world).entries.find(({ name }) => name === 'Shop overview')?.folder
  expect(place()).toBe('Growth/Launch')
  await user.click(screen.getByRole('button', { name: 'Undo' }))
  await waitFor(() => expect(place()).toBe('Growth'))
})

test('a folder is made, renamed and deleted, and what was in it stays', async () => {
  const { user, world } = await files()
  await menuOf(user, 'Growth')
  await user.click(await screen.findByRole('menuitem', { name: 'Rename' }))
  const box = await screen.findByRole('textbox', { name: 'New name of Growth' })
  await user.clear(box)
  await user.type(box, 'Plans{Enter}')
  await (await main()).findByRole('button', { name: 'Plans' })
  expect(sent(world, 'PATCH', '/api/projects/1/folders/')).toEqual([{ path: 'Growth', to: 'Plans' }])

  await menuOf(user, 'Plans')
  await user.click(await screen.findByRole('menuitem', { name: 'Delete folder' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete folder' }))
  await screen.findByText('Plans deleted')
  expect(shell(world).entries).toHaveLength(4)
  expect(await (await main()).findByRole('link', { name: 'Shop overview' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Undo' }))
  await waitFor(() => expect(shell(world).folders).toContain('Plans/Launch'))
  await waitFor(() => expect(shell(world).entries.find(({ name }) => name === 'Sign-ups')?.folder).toBe('Plans/Launch'))
})

test('the search looks in all folders', async () => {
  const { user } = await files()
  await user.type(screen.getByLabelText('Search files'), 'checkout')
  const hits = within(await screen.findByRole('list', { name: 'Files that fit' }))
  expect(await hits.findByRole('link', { name: /new-checkout/ })).toBeTruthy()
  expect(hits.queryByRole('link', { name: /Shop overview/ })).toBeNull()
})

test('several files are moved together', async () => {
  const { user, world } = await files()
  await user.click((await main()).getByRole('button', { name: 'Launch' }))
  await (await main()).findByRole('link', { name: 'Sign-ups' })
  await user.click(screen.getByRole('button', { name: 'Options for files' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Choose several' }))
  await user.click(await screen.findByRole('checkbox', { name: 'Choose Shop overview' }))
  await user.click(screen.getByRole('checkbox', { name: 'Choose Sign-ups' }))
  await user.click(within(screen.getByRole('group', { name: 'Chosen files' })).getByRole('button', { name: 'Move to…' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.click(await dialog.findByRole('radio', { name: 'Project root' }))
  await user.click(dialog.getByRole('button', { name: 'Move to Project root' }))
  await screen.findByText('2 items moved to Project root')
  expect(shell(world).entries.filter(({ folder }) => folder === '')).toHaveLength(2)
})

test('recent things are closed at first', async () => {
  const { user } = await files((world) => {
    shell(world).recent = [{ type: 'feature_flag', ref: '1', name: 'new-checkout', href: 'feature_flags/1', viewed_at: '2026-12-20T09:00:00Z' }]
  })
  const list = () => screen.queryByRole('list', { name: 'Recents' })
  expect(list()).toBeNull()
  await user.click((await main()).getByRole('button', { name: 'Recents' }))
  expect(await within(list()!).findByRole('link', { name: 'new-checkout' })).toBeTruthy()
})
