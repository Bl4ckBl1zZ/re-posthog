import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import { countMore, hasFilters, toFilters } from './activity-search'
import { problemOf, rulesIn } from './channel-types'
import { expiresAt, expiryOptions } from './key-expiry'
import { isNameTaken } from './names'
import { nextStep, previousStep, stepsFor } from './onboarding-steps'
import { cleanPath } from './path-cleaning'
import { accessOf, isOpen, toCsv } from './project-access'
import { chosenProducts, savedTasks } from './quick-start-tasks'
import { accessIn, PRESETS, sameScopes, SCOPE_GROUPS, SCOPE_OBJECTS, searchScopes, withAccess } from './scopes'
import { ALL_SETTINGS, searchSettings, SECTIONS } from './sections'
import { snippets } from './snippets'

const settings = (section: string) => `/project/1/settings/${section}`

test('a server error is shown at its field', async () => {
  const { user } = renderApp(settings('account'))
  await user.type(await screen.findByLabelText('Current password'), 'wrong')
  await user.type(screen.getByLabelText('New password'), 'velvet otter plays')
  await user.click(screen.getByRole('button', { name: 'Change password' }))
  expect(await screen.findByText('This is not your current password.')).toBeTruthy()
  expect(screen.getByLabelText('Current password').getAttribute('aria-invalid')).toBe('true')
})

test('what others look for in the settings of session replay is found too', () => {
  const found = searchSettings('network payloads').flatMap(({ section, settings }) => settings.map(({ id }) => `${section.label}: ${id}`))
  expect(found).toEqual(['Session replay: network-headers-and-payloads'])
})

test('every setting has one place, and is found by its words', () => {
  const places = ALL_SETTINGS.map(({ id, section }) => `${section.to}#${id}`)
  expect(new Set(places).size).toBe(places.length)
  expect(new Set(SECTIONS.map(({ to }) => to)).size).toBe(SECTIONS.length)
  expect(searchSettings('time zone').map(({ section }) => section.label)).toEqual(['Customization'])
  expect(searchSettings('2fa enforce').flatMap(({ settings }) => settings.map(({ id }) => id))).toEqual(['enforce-2fa'])
  expect(searchSettings('nothing like this')).toEqual([])
})

test('the search above the menu leads to the setting', async () => {
  const { user, router } = renderApp(settings('install'))
  await user.type(await screen.findByRole('searchbox', { name: 'Search settings' }), 'base currency')
  const link = await screen.findByRole('link', { name: /Base currency/ })
  expect(screen.queryByRole('link', { name: 'Privacy' })).toBeNull()
  await user.click(link)
  await waitFor(() => expect(router.state.location.pathname).toBe(settings('project')))
  expect(router.state.location.hash).toBe('base-currency')
})

test('pages that were taken apart lead to where their settings are now', async () => {
  const { router } = renderApp(settings('retention'))
  await waitFor(() => expect(router.state.location.pathname).toBe(settings('product-analytics')))
  expect(router.state.location.hash).toBe('project-events-retention')
  await router.navigate({ to: '/project/$teamId/$', params: { teamId: 1, _splat: 'settings/environment-privacy' } })
  await waitFor(() => expect(router.state.location.pathname).toBe(settings('privacy')))
})

test('access of keys', () => {
  expect(accessIn(['insight:read', 'cohort:write'], 'cohort')).toBe('write')
  expect(accessIn(['insight:read'], 'cohort')).toBe('none')
  expect(withAccess(['insight:read', 'person:write'], ['insight', 'query'], 'write')).toEqual(['insight:write', 'person:write', 'query:write'])
  expect(withAccess(['*'], ['insight'], 'read')).toEqual(['insight:read'])
  expect(withAccess(['insight:read'], ['insight'], 'none')).toEqual([])
  expect(sameScopes(['a', 'b'], ['b', 'a'])).toBe(true)
  expect(searchScopes(SCOPE_GROUPS, 'flags feature_flag').flatMap(({ objects }) => objects.map(({ object }) => object))).toEqual(['feature_flag'])
  // The same number as SCOPE_OBJECTS of the server.
  expect(new Set(SCOPE_OBJECTS.map(({ object }) => object)).size).toBe(34)
  expect(PRESETS.filter(({ scopes }) => scopes.includes('*')).map(({ value }) => value)).toEqual(['all_access'])
})

test('the end of a key', () => {
  const now = Date.parse('2026-12-24T10:00:00Z')
  expect(expiresAt('keep', now)).toBeUndefined()
  expect(expiresAt('never', now)).toBeNull()
  expect(expiresAt('7', now)).toBe('2026-12-31T10:00:00.000Z')
  expect(expiryOptions(null).map(({ value }) => value)).not.toContain('keep')
  expect(expiryOptions('2020-01-01T00:00:00Z')[0]?.label).toMatch(/^Expired/)
})

test('who can open which project, and why', () => {
  const project = (id: number, is_private: boolean) => ({ id, name: `P${id}`, is_private, effective_membership_level: 15 as const, environments: [] })
  const user = { uuid: 'u', name: '', email: 'u@example.com' }
  const projects = [project(1, false), project(2, true), project(3, true)]
  const listed = [{ project_id: 2, user: 'u', is_admin: true }]
  expect(accessOf({ level: 1, user }, projects, listed).map(({ role, source }) => [role, source])).toEqual([
    ['member', 'open'],
    ['admin', 'listed'],
    ['none', 'none'],
  ])
  expect(accessOf({ level: 8, user }, projects, []).every(isOpen)).toBe(true)
})

test('no name of a person becomes a formula in a spreadsheet', () => {
  expect(toCsv([['Name', 'Email'], ['=1+1', 'a"b@example.com']])).toBe('"Name","Email"\r\n"\'=1+1","a""b@example.com"')
})

test('path rules run in their order', () => {
  expect(cleanPath('/user/12/orders', [{ regex: '/user/\\d+', alias: '/user/:id' }])).toBe('/user/:id/orders')
  expect(cleanPath('/a', [{ regex: '(?i)a' }, { regex: '(' }])).toBeNull()
})

test('rules for channels, also those that came from the API', () => {
  const [rule] = rulesIn({ customChannelTypeRules: [{ channel_type: 'News', items: [{ key: 'utm_source', op: 'exact', value: 'mail' }] }] })
  expect(rule).toMatchObject({ channel_type: 'News', combiner: 'AND', items: [{ key: 'utm_source', op: 'exact', value: 'mail' }] })
  expect(rulesIn(null)).toEqual([])
  if (!rule) throw new Error('No rule')
  expect(problemOf([rule])).toBeUndefined()
  expect(problemOf([{ ...rule, channel_type: ' ' }])).toBe('Choose a channel type for each rule')
  expect(problemOf([{ ...rule, items: [{ id: 'x', key: 'url', op: 'exact', value: [] }] }])).toBe('Give each condition a value')
  expect(problemOf([{ ...rule, items: [{ id: 'x', key: 'url', op: 'is_set' }] }])).toBeUndefined()
})

test('filters of the activity', () => {
  const teamsOf = (id: string) => (id === '1' ? [1, 3] : [2])
  const search = { view: 'organization', projects: '1,2', from: '-7d', system: false } as const
  expect(toFilters(search, 'Europe/Berlin', teamsOf)).toMatchObject({ teams: '1,3,2', date_from: '-7d', timezone: 'Europe/Berlin', is_system: false })
  // A project sees only itself.
  expect(toFilters({ ...search, view: undefined }, 'UTC', teamsOf).teams).toBeUndefined()
  expect(hasFilters({ view: 'organization' })).toBe(false)
  expect(countMore(search)).toBe(1)
})

test('the steps of a new project', () => {
  expect(stepsFor(false)).not.toContain('invite')
  expect(nextStep(stepsFor(false), 'configure')).toBe('finish')
  expect(previousStep(stepsFor(true), 'products')).toBeUndefined()
  expect(chosenProducts({ settings: { onboarding_products: ['surveys', 'nothing', 'logs'] } })).toEqual(['surveys', 'logs'])
  expect(chosenProducts({ settings: {} })).toEqual(['product_analytics'])
  expect(savedTasks({ settings: { onboarding_tasks: { a: 'completed', b: 'wrong' } } })).toEqual({ a: 'completed' })
})

test('a name that is taken', () => {
  const projects = [{ id: 1, name: 'Web shop' }]
  expect(isNameTaken(' web SHOP ', projects)).toBe(true)
  expect(isNameTaken('Web shop', projects, 1)).toBe(false)
  expect(isNameTaken('', projects)).toBe(false)
})

test('every snippet has the host and the token', () => {
  for (const { id, steps } of snippets('https://a.example', 'phc_x')) {
    const code = steps.map((step) => step.code).join('\n')
    expect(code, id).toContain('https://a.example')
    expect(code, id).toContain('phc_x')
  }
})

test('replacing the token asks for a word', async () => {
  const { user, world } = renderApp(settings('install'))
  await user.click(await screen.findByRole('button', { name: 'Reset project token' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  expect(dialog.getByRole('button', { name: 'Reset' })).toHaveProperty('disabled', true)
  await user.type(dialog.getByRole('textbox'), 'RESET')
  await user.click(dialog.getByRole('button', { name: 'Reset' }))
  await screen.findByText('The project has a new token')
  expect(world.organizations[0]?.teams[0]?.api_token).toMatch(/^phc_new/)
})
