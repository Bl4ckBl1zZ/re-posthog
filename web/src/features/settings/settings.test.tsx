import { screen, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import { describeScopes, toScopes } from './scopes'
import { snippets } from './snippets'

const settings = (section: string) => `/project/1/settings/${section}`

test('an administrator cannot touch owners, and nobody removes the last one', async () => {
  renderApp(settings('members'), (world) => {
    const [organization] = world.organizations
    if (organization) organization.membership_level = 8
  })
  const own = (await screen.findByText('robin@example.com')).closest('tr')
  expect(own && within(own).queryByRole('combobox')).toBeNull()
  expect(screen.getByRole('combobox', { name: 'Role of Kim Sample' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Leave Northwind' })).toBeTruthy()
})

test('the only owner cannot leave', async () => {
  renderApp(settings('members'))
  await screen.findByText('kim@example.com')
  expect(screen.queryByRole('button', { name: 'Leave Northwind' })).toBeNull()
})

test('a server error is shown at its field', async () => {
  const { user } = renderApp(settings('account'))
  await user.type(await screen.findByLabelText('Current password'), 'wrong')
  await user.type(screen.getByLabelText('New password'), 'long enough')
  await user.click(screen.getByRole('button', { name: 'Change password' }))
  expect(await screen.findByText('This is not your current password.')).toBeTruthy()
  expect(screen.getByLabelText('Current password').getAttribute('aria-invalid')).toBe('true')
})

test('scopes', () => {
  expect(toScopes({ insight: 'read', cohort: 'none', person: 'write' })).toEqual(['insight:read', 'person:write'])
  expect(describeScopes(['*'])).toBe('Full access')
  expect(describeScopes(['insight:read', 'unknown:write'])).toBe('Insights (read), unknown (write)')
})

test('every snippet has the host and the token', () => {
  for (const { id, steps } of snippets('https://a.example', 'phc_x')) {
    const code = steps.map((step) => step.code).join('\n')
    expect(code, id).toContain('https://a.example')
    expect(code, id).toContain('phc_x')
  }
})
