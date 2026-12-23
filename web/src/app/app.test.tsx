import { screen, waitFor } from '@testing-library/react'
import { expect, test } from 'vitest'

import { safeNext } from '@/features/auth/routes'
import { renderApp } from '@/testing/render'
import { TEST_PASSWORD } from '@/testing/world'

const heading = (name: string) => screen.findByRole('heading', { level: 1, name })

test('opens the project used last', async () => {
  const { router } = renderApp('/')
  await heading('Dashboards')
  expect(router.state.location.pathname).toBe('/project/1/dashboard')
})

test('a project without events starts with how to send them', async () => {
  const { router } = renderApp('/project/2')
  await heading('Install and token')
  expect(router.state.location.pathname).toBe('/project/2/settings/install')
})

test('a server without accounts asks to be set up', async () => {
  const { router } = renderApp('/', (world) => {
    world.signedIn = false
    world.preflight.initiated = false
  })
  await heading('Set up this server')
  expect(router.state.location.pathname).toBe('/setup')
})

test('signing in forgets everything of the person before', async () => {
  const { user, router } = renderApp('/project/1/insights?a=b', (world) => {
    world.signedIn = false
  })
  await heading('Sign in')
  await user.type(screen.getByLabelText('E-mail'), 'robin@example.com')
  await user.type(screen.getByLabelText('Password'), `${TEST_PASSWORD}{Enter}`)
  await heading('Insights')
  expect(router.state.location.href).toBe('/project/1/insights?a=b')
})

test('a project of someone else is not found', async () => {
  renderApp('/project/999/insights')
  expect(await screen.findByText('Page not found')).toBeTruthy()
})

test('remembers the project that was opened', async () => {
  const { world } = renderApp('/project/7/insights')
  await heading('Insights')
  await waitFor(() => expect(world.teamId).toBe(7))
  expect(world.organizationId).toBe(world.organizations[1]?.id)
})

test.each([
  ['/project/1?a=1#b', '/project/1?a=1#b'],
  ['//evil.example', undefined],
  ['/\\evil.example', undefined],
  ['/.//evil.example', undefined],
  ['/\t/evil.example', undefined],
  ['https://evil.example', undefined],
  ['javascript:alert(1)', undefined],
  [undefined, undefined],
])('after signing in, %s leads to %s', (value, result) => {
  expect(safeNext(value)).toBe(result)
})
