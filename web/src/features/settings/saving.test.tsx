import { act, screen, waitFor } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { toMe } from '@/features/auth/mock'
import { sent, setLevel } from '@/testing/world'

import { snippets } from './snippets'

const settings = (section: string) => `/project/1/settings/${section}`
const PROJECT = '/api/environments/1/'
const pick = async (user: ReturnType<typeof renderApp>['user'], box: string, option: string | RegExp) => {
  await user.click(await screen.findByRole('combobox', { name: box }))
  await user.click(await screen.findByRole('option', { name: option }))
}

test('saves only what was changed, so nothing of a colleague is undone', async () => {
  const { user, world } = renderApp(settings('project'))
  await user.click(await screen.findByRole('switch', { name: /IP addresses/ }))
  const team = world.organizations[0]?.teams[0]
  if (team) team.timezone = 'Asia/Tokyo'
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ anonymize_ips: true }])
  expect(team?.timezone).toBe('Asia/Tokyo')
})

test('turns on counting visitors without cookies', async () => {
  const { user, world } = renderApp(settings('project'))
  await user.click(await screen.findByRole('switch', { name: /without cookies/ }))
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ cookieless_enabled: true }])
})

test('sends each setting as the server expects it', async () => {
  const { user, world } = renderApp(settings('project'))
  await pick(user, 'Weeks start on', 'Monday')
  await pick(user, 'Time zone', 'America/New York')
  const urls = screen.getByLabelText('Web addresses of your app')
  await user.clear(urls)
  await user.type(urls, 'https://a.example{Enter}  https://b.example {Enter}')
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([
    { week_start_day: 1, timezone: 'America/New_York', app_urls: ['https://a.example', 'https://b.example'] },
  ])
})

test('the second factor rule alone does not send the name', async () => {
  const { user, world } = renderApp(settings('organization'), (start) => {
    start.totp = true
  })
  await user.click(await screen.findByRole('switch', { name: /second factor/ }))
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Organisation settings saved')
  expect(sent(world, 'PATCH', `/api/organizations/${world.organizationId}/`)).toEqual([{ enforce_2fa: true }])
})

test('the rights of members are sent alone, and domains as a list', async () => {
  const { user, world } = renderApp(settings('organization'))
  await user.click(await screen.findByRole('switch', { name: /Create projects/ }))
  const domains = screen.getByLabelText('Only let in these e-mail domains')
  await user.type(domains, 'example.com{Enter}, example.org{Enter}')
  await user.click(screen.getByRole('button', { name: 'Save rights' }))
  await screen.findByText('Rights saved')
  expect(sent(world, 'PATCH', `/api/organizations/${world.organizationId}/`)).toEqual([
    { members_can_create_projects: true, allowed_domains: ['example.com', 'example.org'] },
  ])
})

const member = (allowed: boolean) =>
  renderApp(settings('members'), (start) => {
    setLevel(start, 1)
    const [first] = start.organizations
    if (first) Object.assign(first, { members_can_invite: allowed, members_can_create_projects: allowed })
  })

test('members do not invite people or create projects by default', async () => {
  const { user } = member(false)
  await screen.findByRole('heading', { name: 'Members and invites' })
  expect(screen.queryByRole('button', { name: 'Invite someone' })).toBeNull()
  await user.click(screen.getAllByRole('button', { name: /Change project/ })[0]!)
  await screen.findByRole('option', { name: 'Mobile app' })
  expect(screen.queryByRole('option', { name: 'New project' })).toBeNull()
})

test('members invite members and create projects if the organisation allows it', async () => {
  const { user, router } = member(true)
  await user.click((await screen.findAllByRole('button', { name: /Change project/ }))[0]!)
  await user.click(await screen.findByRole('option', { name: 'New project' }))
  await user.type(await screen.findByLabelText('Name'), 'Shop{Enter}')
  await waitFor(() => expect(router.state.location.pathname).toMatch(/settings\/install$/))
  await router.navigate({ to: '/project/$teamId/settings/members', params: { teamId: 1 } })
  await user.click(await screen.findByRole('button', { name: 'Invite someone' }))
  await user.click(await screen.findByRole('combobox', { name: 'Role' }))
  const roles = (await screen.findAllByRole('option')).map((option) => option.textContent)
  expect(roles).toEqual([expect.stringMatching(/^Member/)])
})

test('someone whose address may not enter reads why', async () => {
  const reason = 'This organization only lets in people with an e-mail address of its own domains.'
  renderApp('/', (start) => {
    start.intercept = ({ method, path }) =>
      method === 'GET' && path === '/api/users/@me/'
        ? Response.json({ ...toMe(start), organization: null, team: null, organization_refusal: reason })
        : undefined
  })
  await screen.findByText(reason)
})

test('time zones have their current names', async () => {
  const { user } = renderApp(settings('project'))
  await user.click(await screen.findByRole('combobox', { name: 'Time zone' }))
  for (const name of ['Asia/Kolkata', 'Europe/Kyiv']) expect(await screen.findByRole('option', { name })).toBeTruthy()
  for (const name of ['Asia/Calcutta', 'Europe/Kiev']) expect(screen.queryByRole('option', { name })).toBeNull()
})

test('leaving with unsaved edits asks first', async () => {
  const { user, router, world } = renderApp(settings('project'))
  await user.click(await screen.findByRole('switch', { name: /IP addresses/ }))
  await user.click(screen.getByRole('link', { name: 'Server keys' }))
  await screen.findByRole('alertdialog')
  await user.click(screen.getByRole('button', { name: 'Stay' }))
  expect(router.state.location.pathname).toBe(settings('project'))
  await user.click(screen.getByRole('link', { name: 'Server keys' }))
  await user.click(await screen.findByRole('button', { name: 'Leave without saving' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(settings('server-keys')))
  expect(sent(world, 'PATCH', PROJECT)).toEqual([])
})

test('a new key stays on screen until it is copied, and is nowhere after that', async () => {
  const { user, client, world } = renderApp(settings('api-keys'))
  await user.click(await screen.findByRole('button', { name: 'New key' }))
  let answer = (_: undefined) => {}
  world.intercept = ({ method }) =>
    method === 'POST' ? (new Promise<undefined>((resolve) => (answer = resolve)) as never) : undefined
  await user.type(await screen.findByLabelText('Name'), 'Export{Enter}')
  // The key exists already. Closing now would lose it.
  await waitFor(() => expect(sent(world, 'POST', '/api/personal_api_keys/')).toHaveLength(1))
  await user.keyboard('{Escape}')
  expect(screen.getByRole('dialog')).toBeTruthy()
  await act(async () => {
    answer(undefined)
    await Promise.resolve()
  })
  await screen.findByText(/value_shown_once/)
  await user.keyboard('{Escape}')
  expect(screen.getByText(/value_shown_once/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'I have copied it' }))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  const kept = [...client.getMutationCache().getAll(), ...client.getQueryCache().getAll()].map(({ state }) => state)
  await waitFor(() => expect(JSON.stringify(client.getMutationCache().getAll().map(({ state }) => state))).not.toContain('value_shown_once'))
  expect(JSON.stringify(kept.filter((state) => 'dataUpdatedAt' in state))).not.toContain('value_shown_once')
})

test('administrators cannot make owners', async () => {
  const { user } = renderApp(settings('members'), (world) => setLevel(world, 8))
  await user.click(await screen.findByRole('combobox', { name: 'Role of Kim Sample' }))
  expect(await screen.findByRole('option', { name: /Administrator/ })).toBeTruthy()
  expect(screen.queryByRole('option', { name: /Owner/ })).toBeNull()
  await user.keyboard('{Escape}')
  await user.click(screen.getByRole('button', { name: 'Invite someone' }))
  await user.click(await screen.findByRole('combobox', { name: 'Role' }))
  expect(await screen.findByRole('option', { name: /Member/ })).toBeTruthy()
  expect(screen.queryByRole('option', { name: /Owner/ })).toBeNull()
})

test('an invite that the server refuses says why at the address', async () => {
  const { user } = renderApp(settings('members'))
  await user.click(await screen.findByRole('button', { name: 'Invite someone' }))
  await user.type(await screen.findByLabelText('E-mail'), 'broken@example.com{Enter}')
  expect(await screen.findByText('Mail to this address is refused.')).toBeTruthy()
  expect(screen.getByLabelText('E-mail').getAttribute('aria-invalid')).toBe('true')
})

test('the web snippet keeps calls that come before the script has loaded', () => {
  const [web] = snippets('https://a.example', 'phc_x')
  const [code] = web?.steps.map((step) => step.code) ?? []
  const script = /<script>([\s\S]*?)<\/script>/.exec(code ?? '')?.[1] ?? ''
  const page = document.implementation.createHTMLDocument()
  page.head.append(page.createElement('script'))
  type Stub = unknown[] & { capture: (...a: unknown[]) => void; people: unknown[] & { set: (...a: unknown[]) => void } }
  const target = { document: page } as unknown as Record<string, Stub> & { posthog: Stub }
  // eslint-disable-next-line @typescript-eslint/no-implied-eval, @typescript-eslint/no-unsafe-call
  new Function('window', 'document', `with (window) { ${script}\n;window.posthog.capture('early', { a: 1 }) }`)(target, page)
  target.posthog.people.set({ b: 2 })
  expect([...target.posthog]).toEqual([['capture', 'early', { a: 1 }]])
  expect([...target.posthog.people]).toEqual([['set', { b: 2 }]])
  expect((target.posthog as unknown as { _i: unknown })._i).toEqual([
    ['phc_x', expect.objectContaining({ api_host: 'https://a.example' }), 'posthog'],
  ])
  expect(page.querySelector('script[src]')?.getAttribute('src')).toBe('https://a.example/static/array.js')
})

test('the error of a query that failed is not a dead end', async () => {
  const { user, world } = renderApp(settings('project'), (start) => {
    start.intercept = ({ path }) => (path === PROJECT ? fail(500, 'error', 'It went wrong.') : undefined)
  })
  await screen.findByText('It went wrong.')
  world.intercept = null
  await user.click(screen.getByRole('button', { name: 'Try again' }))
  expect(await screen.findByLabelText('Web addresses of your app')).toBeTruthy()
  vi.restoreAllMocks()
})

test('leaving with another name in the account asks first', async () => {
  const { user } = renderApp(settings('account'))
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  await user.click(screen.getByRole('link', { name: 'Personal API keys' }))
  expect(await screen.findByRole('alertdialog')).toBeTruthy()
})

test('new backup codes cannot be closed while the server makes them', async () => {
  const { user, world } = renderApp(settings('security'), (start) => void (start.totp = true))
  await user.click(await screen.findByRole('button', { name: 'Make new backup codes' }))
  world.intercept = () => new Promise<Response>(() => undefined)
  await user.type(await screen.findByLabelText('Your password'), 'x{Enter}')
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Close' })).toBeNull())
  await user.keyboard('{Escape}')
  expect(screen.getByRole('dialog')).toBeTruthy()
})

test('what new insights start with is a setting', async () => {
  const { user, world } = renderApp(settings('filters'))
  await user.click(await screen.findByRole('switch', { name: 'Leave them out of new insights and lists' }))
  await user.click(screen.getByRole('button', { name: 'Save changes' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ settings: { test_account_filters_default_checked: true } }])
})
