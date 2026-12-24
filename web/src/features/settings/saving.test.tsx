import { screen, waitFor, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { toMe } from '@/features/auth/mock'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

import { starting } from './mock'
import { snippets } from './snippets'

const settings = (section: string) => `/project/1/settings/${section}`
const PROJECT = '/api/environments/1/'
type User = ReturnType<typeof renderApp>['user']
const pick = async (user: User, box: string, option: string | RegExp) => {
  await user.click(await screen.findByRole('combobox', { name: box }))
  await user.click(await screen.findByRole('option', { name: option }))
}

test('a switch saves only itself, at once, so nothing of a colleague is undone', async () => {
  const { user, world } = renderApp(settings('privacy'))
  const box = await screen.findByRole('switch', { name: 'Discard client IP data' })
  const team = world.organizations[0]?.teams[0]
  if (team) team.timezone = 'Asia/Tokyo'
  await user.click(box)
  expect(box.getAttribute('aria-checked')).toBe('true')
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ anonymize_ips: true }])
  expect(team?.timezone).toBe('Asia/Tokyo')
})

test('a switch that the server refuses goes back', async () => {
  const { user, world } = renderApp(settings('privacy'))
  const box = await screen.findByRole('switch', { name: 'Do not store persons' })
  world.intercept = ({ method }) => (method === 'PATCH' ? fail(500, 'error', 'It went wrong.') : undefined)
  await user.click(box)
  await screen.findByText('This was not saved')
  await waitFor(() => expect(box.getAttribute('aria-checked')).toBe('false'))
})

test('turns on counting visitors without cookies', async () => {
  const { user, world } = renderApp(settings('web-analytics'))
  await user.click(await screen.findByRole('switch', { name: 'Count visitors without cookies' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ cookieless_enabled: true }])
})

test('what moves past charts is asked for first', async () => {
  const { user, world } = renderApp(settings('project'))
  await pick(user, 'Weeks start on', 'Monday')
  let dialog = within(await screen.findByRole('dialog', { name: 'Change the first day of the week to Monday?' }))
  expect(sent(world, 'PATCH', PROJECT)).toEqual([])
  await user.click(dialog.getByRole('button', { name: 'Change first day' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT)).toEqual([{ week_start_day: 1 }]))
  await pick(user, 'Time zone', 'America/New York')
  dialog = within(await screen.findByRole('dialog', { name: 'Change the time zone to America/New York?' }))
  await user.click(dialog.getByRole('button', { name: 'Change time zone' }))
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT)).toEqual([{ week_start_day: 1 }, { timezone: 'America/New_York' }]))
  // With the same days there is nothing to ask.
  await pick(user, 'Time zone', 'America/Toronto')
  await waitFor(() => expect(sent(world, 'PATCH', PROJECT).at(-1)).toEqual({ timezone: 'America/Toronto' }))
})

test('web addresses are changed one by one', async () => {
  const { user, world } = renderApp(settings('web-analytics'))
  await user.click(await screen.findByRole('button', { name: 'Add authorized URL' }))
  const box = screen.getByRole('textbox', { name: 'Web address' })
  await user.clear(box)
  await user.type(box, 'b.example{Enter}')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([])
  await user.clear(box)
  await user.type(box, 'https://b.example{Enter}')
  await screen.findByText('https://b.example')
  await user.click(await screen.findByRole('button', { name: 'Remove https://shop.example.com' }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', PROJECT)).toEqual([
      { app_urls: ['https://shop.example.com', 'https://b.example'] },
      { app_urls: ['https://b.example'] },
    ]),
  )
})

test('rules of the organisation are sent alone, and domains as a list', async () => {
  const { user, world, router } = renderApp(settings('members'), (start) => void (start.totp = true))
  const path = `/api/organizations/${world.organizationId}/`
  await user.click(await screen.findByRole('switch', { name: 'Enforce 2FA' }))
  await waitFor(() => expect(sent(world, 'PATCH', path)).toEqual([{ enforce_2fa: true }]))
  await user.click(await screen.findByRole('switch', { name: /^Members can create new projects/ }))
  await waitFor(() => expect(sent(world, 'PATCH', path).at(-1)).toEqual({ members_can_create_projects: true }))
  await router.navigate({ to: '/project/$teamId/settings/organization-authentication', params: { teamId: 1 } })
  await user.type(await screen.findByLabelText('Only let in these e-mail domains'), 'example.com{Enter}, example.org{Enter}')
  await user.click(screen.getByRole('button', { name: 'Save domains' }))
  await waitFor(() => expect(sent(world, 'PATCH', path).at(-1)).toEqual({ allowed_domains: ['example.com', 'example.org'] }))
})

test('a notice for all members has a message, and a button if it has both parts', async () => {
  const { user, world } = renderApp(settings('organization'))
  const path = `/api/organizations/${world.organizationId}/`
  await user.type(await screen.findByLabelText('Message'), 'Read this')
  await user.type(screen.getByLabelText('Text of the button (optional)'), 'More')
  const form = within(screen.getByLabelText('Message').closest('form') ?? document.body)
  expect(form.getByRole('button', { name: 'Save' }).getAttribute('aria-disabled')).toBe('true')
  await user.type(screen.getByLabelText('Address of the button (optional)'), 'https://example.com/policy')
  await user.click(form.getByRole('button', { name: 'Save' }))
  await screen.findByText('Member notice saved')
  expect(sent(world, 'PATCH', path)).toEqual([
    { member_notice: { message: 'Read this', action: { label: 'More', url: 'https://example.com/policy' } } },
  ])
})

/** Opens the list of projects in the menu above the sidebar. */
async function openProjects(user: User) {
  const [menu] = await screen.findAllByRole('button', { name: /Change project/ })
  if (!menu) throw new Error('There is no menu')
  await user.click(menu)
  await user.click(await screen.findByRole('menuitem', { name: 'Web shop' }))
  await screen.findByRole('menuitem', { name: 'Mobile app' })
}

const member = (allowed: boolean) =>
  renderApp(settings('members'), (start) => {
    setLevel(start, 1)
    const [first] = start.organizations
    if (first) Object.assign(first, { members_can_invite: allowed, members_can_create_projects: allowed })
  })

test('members do not create projects by default', async () => {
  const { user } = member(false)
  await openProjects(user)
  expect(screen.queryByRole('menuitem', { name: 'New project' })).toBeNull()
})

test('members create projects if the organisation allows it', async () => {
  const { user, router, world } = member(true)
  await openProjects(user)
  expect(screen.getByRole('menuitem', { name: 'New project' })).toBeTruthy()
  await router.navigate({ to: '/new-project' })
  await user.type(await screen.findByLabelText('Name'), 'Shop{Enter}')
  await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/project\/\d+\/onboarding$/))
  expect(sent(world, 'POST', `/api/organizations/${world.organizationId}/projects/`)).toEqual([{ name: 'Shop' }])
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
  await user.type(await screen.findByLabelText('Name'), ' 2')
  await user.click(screen.getByRole('link', { name: 'Project secret API keys' }))
  await screen.findByRole('alertdialog')
  await user.click(screen.getByRole('button', { name: 'Stay' }))
  expect(router.state.location.pathname).toBe(settings('project'))
  await user.click(await screen.findByRole('link', { name: 'Project secret API keys' }))
  await user.click(await screen.findByRole('button', { name: 'Leave without saving' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(settings('server-keys')))
  expect(sent(world, 'PATCH', '/api/projects/1/')).toEqual([])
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
  expect(await screen.findByRole('combobox', { name: 'Time zone' })).toBeTruthy()
  vi.restoreAllMocks()
})

test('leaving with another name in the account asks first', async () => {
  const { user } = renderApp(settings('account'))
  await user.type(await screen.findByLabelText('Name'), ' Jr')
  await user.click(screen.getByRole('link', { name: 'Personal API keys' }))
  expect(await screen.findByRole('alertdialog')).toBeTruthy()
})

test('new backup codes cannot be closed while the server makes them', async () => {
  const { user, world } = renderApp(settings('account'), (start) => void (start.totp = true))
  await user.click(await screen.findByRole('button', { name: 'Make new backup codes' }))
  world.intercept = () => new Promise<Response>(() => undefined)
  await user.type(await screen.findByLabelText('Your password'), 'x{Enter}')
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Close' })).toBeNull())
  await user.keyboard('{Escape}')
  expect(screen.getByRole('dialog')).toBeTruthy()
})

test('what new insights start with is a setting', async () => {
  const { user, world } = renderApp(settings('project'))
  await user.click(await screen.findByRole('switch', { name: 'Enable this filter on all new insights' }))
  await screen.findByText('Project settings saved')
  expect(sent(world, 'PATCH', PROJECT)).toEqual([{ settings: { test_account_filters_default_checked: true } }])
})

test('all insights get the filter only after a question, and only if there is one', async () => {
  const filters = [{ type: 'person' as const, key: 'email', operator: 'not_icontains' as const, value: '@example.com' }]
  const { user, world } = renderApp(settings('project'), (start) => void (starting(start).environment = { test_account_filters: filters }))
  await user.click(await screen.findByRole('button', { name: 'Turn on for existing insights' }))
  const dialog = within(await screen.findByRole('dialog', { name: /Turn the internal and test user filter on/ }))
  await user.click(dialog.getByRole('button', { name: 'Turn the filter on' }))
  await screen.findByText('4 insights changed.')
  expect(sent(world, 'POST', `${PROJECT}apply_test_account_filter/`)).toEqual([{ enabled: true }])
})
