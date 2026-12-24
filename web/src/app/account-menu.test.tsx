import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { membership } from '@/features/settings/mock'
import { shell } from '@/features/shell/mock'
import { renderApp } from '@/testing/render'
import { sent, setLevel, type World } from '@/testing/world'

// One in the sidebar and one in the bar of phones.
async function open(path: string, prepare?: (world: World) => void) {
  const app = renderApp(path, prepare)
  const [button] = await screen.findAllByRole('button', { name: /Account\. Change project/ })
  await app.user.click(button!)
  await screen.findByRole('menuitem', { name: 'Sign out' })
  return app
}

test('another project shows the same page', async () => {
  const { user, router } = await open('/project/1/cohorts')
  await user.click(screen.getByRole('menuitem', { name: 'Web shop' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Mobile app' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/2/cohorts'))
})

test('another environment keeps the insight open', async () => {
  const { user, router } = await open('/project/1/insights/abc123')
  await user.click(screen.getByRole('menuitem', { name: 'Production' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Staging' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/3/insights/abc123'))
})

test('an invite is shown and accepted here', async () => {
  const { user, router, world } = await open('/project/1/cohorts', (start) => {
    shell(start).invites = [
      { id: 'i9', organization_id: 'o9', organization_name: 'Bakery', invited_by: 'Kim', created_at: '2026-12-20T09:00:00Z' },
    ]
  })
  await user.click(await screen.findByRole('menuitem', { name: /Northwind.*with an invite/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Join Bakery' }))
  await screen.findByText('You have joined Bakery')
  expect(sent(world, 'POST', '/api/users/@me/invites/i9/')).toHaveLength(1)
  await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/project\/50\//))
})

test('projects with the same tag stand together, with their logos', async () => {
  const { user } = await open('/project/1/cohorts', ({ organizations: [first] }) => {
    if (first?.projects[1]) Object.assign(first.projects[1], { tags: ['apps'], picture: 3 })
  })
  await user.click(screen.getByRole('menuitem', { name: 'Web shop' }))
  const mobile = await screen.findByRole('menuitem', { name: 'Mobile app' })
  expect(mobile.querySelector('img')?.getAttribute('src')).toBe('/api/projects/2/picture/?v=3')
  const list = mobile.closest('[role=menu]')?.textContent ?? ''
  const places = ['apps', 'Mobile app', 'no tag', 'Web shop'].map((text) => list.indexOf(text))
  expect(places).not.toContain(-1)
  expect(places).toEqual(places.toSorted((a, b) => a - b))
})

test('a new project and invites are dialogs over the page', async () => {
  const { user, router } = await open('/project/1/cohorts')
  await user.click(screen.getByRole('menuitem', { name: 'Invite members' }))
  expect(await screen.findByRole('dialog', { name: /invite/i })).toBeTruthy()
  await user.keyboard('{Escape}')
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  await user.click(screen.getAllByRole('button', { name: /Account\. Change project/ })[0]!)
  await user.click(await screen.findByRole('menuitem', { name: 'Web shop' }))
  await user.click(await screen.findByRole('menuitem', { name: 'New project' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Create a project within Northwind' }))
  expect(router.state.location.pathname).toBe('/project/1/cohorts')
  await user.type(dialog.getByLabelText('Name'), 'Docs{Enter}')
  await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/project\/\d+\/onboarding$/))
})

test('plain members see no "Invite members"', async () => {
  await open('/project/1/cohorts', (world) => setLevel(world, 1))
  expect(screen.queryByRole('menuitem', { name: 'Invite members' })).toBeNull()
  expect(screen.queryByRole('menuitem', { name: 'Instance' })).toBeNull()
  expect(screen.getByRole('menuitem', { name: 'Project settings' })).toBeTruthy()
})

test('a project is made private, and somebody is added', async () => {
  const { user, world } = await open('/project/1/cohorts', (start) => {
    start.intercept = ({ method, path }) => {
      const project = start.organizations[0]?.projects[0]
      if (method !== 'PATCH' || path !== '/api/projects/1/' || !project) return undefined
      project.is_private = true
      return Response.json(project)
    }
  })
  await user.click(screen.getByRole('menuitem', { name: 'Who has access' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Who has access to Web shop' }))
  await user.click(await dialog.findByRole('radio', { name: 'Only chosen people' }))
  await screen.findByText('Only chosen people can open this project now')
  expect(sent(world, 'PATCH', '/api/projects/1/')).toEqual([{ is_private: true }])

  await user.click(await dialog.findByRole('combobox', { name: 'Add somebody' }))
  await user.click(await screen.findByRole('option', { name: /Alex Placeholder/ }))
  await waitFor(() => expect(sent(world, 'PUT', '/api/projects/1/members/u3/')).toEqual([{ is_admin: false }]))
  await user.click(await dialog.findByRole('button', { name: 'Remove Alex Placeholder' }))
  await waitFor(() => expect(membership(world).listed.filter(({ project_id }) => project_id === 1)).toEqual([]))
})

test('opening a private project to everybody asks first', async () => {
  const { user, world } = await open('/project/1/cohorts', ({ organizations: [first] }) => {
    if (first?.projects[0]) first.projects[0].is_private = true
  })
  await user.click(screen.getByRole('menuitem', { name: 'Who has access' }))
  const dialog = within(await screen.findByRole('dialog', { name: /Who has access/ }))
  await user.click(await dialog.findByRole('radio', { name: 'Everybody in Northwind' }))
  await screen.findByRole('alertdialog', { name: 'Open this project to everybody?' })
  expect(sent(world, 'PATCH', '/api/projects/1/')).toEqual([])
})

test('the keys g and p open the list of projects', async () => {
  const { user, router } = renderApp('/project/1/annotations')
  await screen.findAllByRole('navigation', { name: 'Main' })
  await user.keyboard('gp')
  await user.type(await screen.findByRole('combobox', { name: 'Search projects' }), 'mobile{Enter}')
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/2/annotations'))
})
