import type { Page } from '@playwright/test'

import { starting } from '@/features/settings/mock'
import { sent, setLevel, TEST_CODE, TEST_PASSWORD } from '@/testing/world'

import { expect, test } from './fixtures'

const settings = (section: string) => `/project/1/settings/${section}`
const heading = (page: Page, name: string) => page.getByRole('heading', { level: 1, name })
const act = async (page: Page, of: string, action: string) => {
  await page.getByRole('button', { name: `Actions for ${of}` }).click()
  await page.getByRole('menuitem', { name: action }).click()
}

test.beforeEach(({ context, baseURL }) =>
  context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: baseURL ?? '' }),
)

test('customization of a project', async ({ page, checkPage }) => {
  await page.goto(settings('project'))
  await expect(heading(page, 'Settings - Customization')).toBeVisible()
  await expect(page.getByLabel('Name', { exact: true })).toHaveValue('Web shop')
  await checkPage('settings-project')
  await page.getByLabel('Name', { exact: true }).fill('Shop')
  await page.getByRole('button', { name: 'Rename project' }).click()
  await expect(page.getByText('Project name saved')).toBeVisible()
  await page.getByRole('combobox', { name: 'Time zone' }).click()
  await expect(page.getByPlaceholder('Search time zones')).toBeFocused()
  await page.keyboard.type('new york')
  await page.getByRole('option', { name: 'America/New York' }).click()
  await checkPage('settings-time-zone')
  await page.getByRole('button', { name: 'Change time zone' }).click()
  await expect(page.getByText('Project settings saved')).toBeVisible()
  await page.reload()
  await expect(page.getByRole('combobox', { name: 'Time zone' })).toHaveText('America/New York')
})

test('every page of the settings', async ({ page, checkPage }) => {
  const pages = {
    'product-analytics': 'Product analytics',
    'web-analytics': 'Web analytics',
    'error-tracking': 'Error tracking',
    experiments: 'Experiments',
    'feature-flags': 'Feature flags',
    surveys: 'Surveys',
    autocapture: 'Autocapture',
    privacy: 'Privacy',
    'access-control': 'Access control',
    'danger-zone': 'Danger zone',
    'organization-authentication': 'Authentication',
    'organization-security': 'Security',
    'organization-danger-zone': 'Delete organisation',
    customization: 'Customization',
    'account-danger-zone': 'Delete account',
  }
  for (const [address, name] of Object.entries(pages)) {
    await page.goto(settings(address))
    await expect(heading(page, `Settings - ${name}`)).toBeVisible()
    await checkPage(`settings-${address}`)
  }
})

test('the menu of the settings and its search', async ({ page, checkPage }) => {
  await page.goto(settings('install'))
  if ((page.viewportSize()?.width ?? 1440) < 768) await page.getByRole('button', { name: 'Settings menu' }).click()
  const menu = page.getByRole('navigation', { name: 'Settings' })
  await menu.getByRole('button', { name: 'Products' }).click()
  await expect(menu.getByRole('link', { name: 'Surveys' })).toHaveCount(0)
  await page.getByRole('searchbox', { name: 'Search settings' }).fill('second factor enforce')
  await checkPage('settings-search')
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(/\/settings\/members#enforce-2fa$/)
  await expect(page.getByRole('heading', { name: 'Two-factor authentication' })).toBeInViewport()
})

test('delete a project', async ({ page, checkPage }) => {
  await page.goto('/project/2/settings/danger-zone')
  await page.getByRole('button', { name: 'Delete project' }).click()
  const dialog = page.getByRole('alertdialog')
  await expect(dialog.getByRole('button', { name: 'Delete project' })).toBeDisabled()
  await dialog.getByRole('textbox').fill('Mobile app')
  await checkPage('delete-project')
  await dialog.getByRole('button', { name: 'Delete project' }).click()
  await expect(heading(page, 'Home')).toBeVisible()
  await page.goto('/project/2/dashboard')
  await expect(page.getByText('Page not found', { exact: true })).toBeVisible()
})

test('token and snippets', async ({ page, checkPage, baseURL }) => {
  await page.goto(settings('install'))
  await expect(page.getByText('Receiving events')).toBeVisible()
  const snippet = page.getByRole('region', { name: 'Add this inside' })
  await expect(snippet).toContainText(`api_host: "${baseURL}"`)
  await expect(snippet).toContainText('/static/array.js')
  await checkPage('settings-install')
  await page.getByRole('tab', { name: 'Python' }).click()
  await expect(page.getByRole('region', { name: 'Send an event' })).toContainText('phc_test0001')
  await checkPage('settings-install-python')
  await page.getByRole('button', { name: 'Copy token' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^phc_test0001/)
  await page.getByRole('button', { name: 'Reset project token' }).click()
  const dialog = page.getByRole('alertdialog')
  await dialog.getByRole('textbox').fill('RESET')
  await dialog.getByRole('button', { name: 'Reset', exact: true }).click()
  await expect(page.getByText('The project has a new token')).toBeVisible()
  await expect(page.getByRole('region', { name: 'Send an event' })).toContainText('phc_new')
})

test('personal keys are shown once', async ({ page, checkPage }) => {
  await page.goto(settings('api-keys'))
  await expect(page.getByRole('button', { name: 'Nightly export', exact: true })).toBeVisible()
  await checkPage('settings-api-keys')
  await page.getByRole('button', { name: 'Create personal API key' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Label').fill('Reports')
  await expect(dialog.getByRole('button', { name: 'Create key' })).toBeDisabled()
  await dialog.getByRole('searchbox', { name: 'Search scopes' }).fill('cohorts')
  await dialog.getByRole('radiogroup', { name: 'Access to Cohorts' }).getByRole('radio', { name: 'Read' }).click()
  await checkPage('key-create')
  await dialog.getByRole('button', { name: 'Create key' }).click()
  await expect(page.getByText(/^phx_example_value/)).toBeVisible()
  await checkPage('key-created')
  // Neither the shortcut for search nor the Back button may lose it.
  await page.keyboard.press('Control+k')
  // Back would leave the app here, so the browser asks. Somebody who stays still has the key.
  const asked = page.waitForEvent('dialog')
  await page.evaluate(() => window.history.back())
  const question = await asked
  expect(question.type()).toBe('beforeunload')
  await question.dismiss()
  await expect(page.getByText(/^phx_example_value/)).toBeVisible()
  await page.getByRole('button', { name: 'I have copied it' }).click()
  await expect(page.getByText(/^phx_example_value/)).toHaveCount(0)
  await act(page, 'Reports', 'Roll')
  await checkPage('key-roll')
  await page.keyboard.press('Escape')
  await act(page, 'Reports', 'Delete')
  await page.getByRole('alertdialog').getByRole('button', { name: /Delete/ }).click()
  await expect(page.getByRole('button', { name: 'Reports', exact: true })).toHaveCount(0)
})

test('keys of the project', async ({ page, checkPage, world }) => {
  await page.goto(settings('server-keys'))
  await expect(page.getByText(/^No .*keys yet$/)).toBeVisible()
  await checkPage('settings-server-keys')
  setLevel(world, 1)
  await page.reload()
  await expect(heading(page, 'Settings - Project secret API keys')).toBeVisible()
  await expect(page.getByText('Only administrators can see and make project secret API keys.')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Create project secret API key' })).toHaveCount(0)
})

test('organisation', async ({ page, checkPage }) => {
  await page.goto(settings('organization'))
  await expect(page.getByLabel('Name', { exact: true })).toHaveValue('Northwind')
  await checkPage('settings-organization')
  await page.getByLabel('Name', { exact: true }).fill('Northwind Ltd')
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.getByText('Organisation settings saved')).toBeVisible()
  await page.getByLabel('Message').fill('Do not export personal data')
  await expect(page.getByText('Preview')).toBeVisible()
  await checkPage('settings-member-notice')
})

test('members and invites', async ({ page, checkPage }) => {
  await page.goto(settings('members'))
  await expect(page.getByText('kim@example.com')).toBeVisible()
  await expect(page.getByText('old@example.com')).toBeVisible()
  await checkPage('settings-members')
  await act(page, 'Alex Placeholder', 'Upgrade to administrator')
  await expect(page.getByText('Alex Placeholder is now administrator')).toBeVisible()
  await act(page, 'Alex Placeholder', 'Manage project access')
  await checkPage('member-projects')
  await page.keyboard.press('Escape')

  await page.getByRole('button', { name: 'Invite team member' }).click()
  await page.getByRole('textbox', { name: 'E-mail address 1' }).fill('kim@example.com')
  await expect(page.getByText('This person is already a member of the organisation')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Invite 1 team member' })).toBeDisabled()
  await page.getByRole('textbox', { name: 'E-mail address 1' }).fill('sam@example.com')
  await page.getByRole('button', { name: 'Add', exact: true }).click()
  await page.getByRole('textbox', { name: 'E-mail address 2' }).fill('lee@example.com')
  // Away from the tooltip of the button that has come below the mouse.
  await page.mouse.move(0, 0)
  await checkPage('invite-create')
  await page.getByRole('button', { name: 'Invite 2 team members' }).click()
  await expect(page.getByText('Invited 2 team members')).toBeVisible()
  await expect(page.getByText('lee@example.com')).toBeVisible()

  await act(page, 'Kim Sample', 'Remove from organisation')
  await checkPage('member-remove')
  await page.getByRole('dialog').getByRole('button', { name: 'Remove' }).click()
  await expect(page.getByText('kim@example.com')).toHaveCount(0)
})

test('a new password for a member, without e-mail', async ({ page, checkPage, world }) => {
  world.preflight.email_service_available = false
  await page.goto(settings('members'))
  await act(page, 'Kim Sample', 'Make a link for a new password')
  await page.getByRole('button', { name: 'Make link' }).click()
  await expect(page.getByText(/\/reset\/reset-token$/)).toBeVisible()
  await checkPage('member-reset')
  await page.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('a member sees settings but cannot change them', async ({ page, checkPage, world }) => {
  setLevel(world, 1)
  await page.goto(settings('project'))
  await expect(page.getByText('Only administrators can change these settings.')).toBeVisible()
  await expect(page.getByLabel('Name', { exact: true })).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Rename project' })).toHaveCount(0)
  await checkPage('settings-project-member')
})

test('account and password', async ({ page, checkPage, world }) => {
  await page.goto(settings('account'))
  await expect(page.getByText('Safari 26 on iOS')).toBeVisible()
  await checkPage('settings-account')
  await page.getByLabel('Name', { exact: true }).fill('Robyn')
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.getByText('Your name was saved')).toBeVisible()
  await page.getByLabel('Current password').fill('nope')
  await page.getByLabel('New password').fill('a new good password')
  await page.getByRole('button', { name: 'Change password' }).click()
  await expect(page.getByText('This is not your current password.')).toBeVisible()
  await page.getByLabel('Current password').fill(TEST_PASSWORD)
  await page.getByRole('button', { name: 'Change password' }).click()
  await expect(page.getByText('Password changed')).toBeVisible()
  await expect(page.getByLabel('New password')).toHaveValue('')
  expect(world.user.password).toBe('a new good password')
})

test('another address, and the end of the account', async ({ page, checkPage }) => {
  await page.goto(settings('account'))
  await page.getByRole('button', { name: 'Change e-mail address' }).click()
  await expect(page.getByLabel('New e-mail address')).toBeFocused()
  await checkPage('settings-account-email')
  await page.getByLabel('New e-mail address').fill('new@example.com')
  await page.getByLabel('Your password').fill(TEST_PASSWORD)
  await page.getByRole('button', { name: 'Change address' }).click()
  await expect(page.getByText(/We sent a link to new@example.com/)).toBeVisible()
  await page.goto(settings('account-danger-zone'))
  await page.getByRole('button', { name: 'Delete account' }).click()
  await checkPage('settings-account-delete')
})

test('second factor on and off', async ({ page, checkPage }) => {
  const confirm = async (action: string, password = TEST_PASSWORD) => {
    await page.getByLabel('Your password').fill(password)
    await page.getByRole('button', { name: action }).click()
  }
  await page.goto(settings('account'))
  await page.getByRole('button', { name: 'Set up second factor' }).click()
  await confirm('Continue', 'wrong')
  await expect(page.getByText('This is not your current password.')).toBeVisible()
  await confirm('Continue')
  await expect(page.getByRole('img', { name: /QR code/ })).toBeVisible()
  await checkPage('two-factor-setup')
  await page.getByLabel('Code from the app').fill(TEST_CODE)
  await page.getByRole('button', { name: 'Turn on' }).click()
  await page.getByRole('button', { name: 'I have stored them' }).click()
  await expect(page.getByText('10 backup codes left.')).toBeVisible()
  await page.getByRole('button', { name: 'Make new backup codes' }).click()
  await confirm('Make new codes')
  await expect(page.getByText('test-code-01')).toBeVisible()
  await page.getByRole('button', { name: 'I have stored them' }).click()
  await page.getByRole('button', { name: 'Turn off' }).click()
  await confirm('Turn off second factor')
  await expect(page.getByRole('button', { name: 'Set up second factor' })).toBeVisible()
})

test('active sessions', async ({ page }) => {
  await page.goto(settings('account'))
  await page.getByRole('button', { name: 'Sign out Safari 26 on iOS' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Sign out' }).click()
  await expect(page.getByText('Safari 26 on iOS')).toHaveCount(0)
  await page.getByRole('button', { name: 'Sign out everywhere else' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Sign out everywhere else' }).click()
  await expect(page.getByText('Firefox 146 on Linux')).toHaveCount(0)
  await expect(page.getByText('Chrome 143 on Windows')).toBeVisible()
})

test('activity logs', async ({ page, checkPage }) => {
  await page.goto(settings('activity'))
  const list = page.getByRole('list', { name: 'Activity' })
  await expect(list.getByText('project settings Production')).toBeVisible()
  await checkPage('settings-activity')
  await page.getByRole('button', { name: 'Expand activity details' }).nth(1).click()
  await expect(page.getByRole('group', { name: 'Old and new value' }).first()).toBeVisible()
  await page.getByRole('button', { name: 'More filters' }).click()
  await checkPage('settings-activity-open')
  await page.getByRole('searchbox', { name: 'Field' }).fill('active')
  await expect(page).toHaveURL(/field=active/)
  await expect(page.getByText('No more results')).toBeVisible()
})

test('events are dropped only after a look at what that costs', async ({ page, checkPage, world }) => {
  await page.goto('/project/1/data-management/event-filtering')
  await expect(page.getByText('Filter is disabled')).toBeVisible()
  await checkPage('event-filter-empty')
  await page.getByRole('button', { name: 'Add condition' }).click()
  await page.getByLabel('Value').fill('health check')
  await page.getByRole('button', { name: 'Add group' }).click()
  await page.getByLabel('Value').nth(1).fill('$autocapture')
  await page.getByRole('button', { name: 'Add test case' }).click()
  await page.getByLabel('Event', { exact: true }).fill('health check')
  await expect(page.getByText('The test passes')).toBeVisible()
  await expect(page.getByText(/of 1,000 events \(30%\)/)).toBeVisible()
  await checkPage('event-filter')
  await page.getByRole('radio', { name: 'Live' }).click()
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByRole('dialog').getByText(/of 1,000 events \(30%\)/)).toBeVisible()
  await checkPage('event-filter-ask')
  await page.getByRole('button', { name: 'Drop these events' }).click()
  await expect(page.getByText('Filter is active')).toBeVisible()
  expect(sent(world, 'PATCH', '/api/environments/1/')).toHaveLength(1)
})

test('parts of the filter are dragged', async ({ page, world }) => {
  const name = (value: string) => ({ type: 'condition', field: 'event_name', operator: 'exact', value })
  starting(world).environment = {
    settings: {
      event_filter: { type: 'or', children: [name('a'), name('b'), { type: 'and', children: [name('c')] }] },
    },
  }
  await page.goto('/project/1/data-management/event-filtering')
  // A small window scrolls while something is dragged, and the mouse is then above another part.
  await page.setViewportSize({ width: page.viewportSize()?.width ?? 1440, height: 1600 })
  const group = page.getByRole('group', { name: 'Group 3' })
  await page.getByRole('button', { name: 'Move part 1' }).dragTo(group.getByRole('button', { name: 'Add condition' }))
  await expect(page.getByRole('group', { name: 'Group 2' }).getByLabel('Value')).toHaveCount(2)
})

test('a tour through a new project', async ({ page, checkPage }) => {
  await page.goto('/project/2/onboarding')
  await page.getByRole('button', { name: /^Web analytics/ }).click()
  await page.getByRole('button', { name: /^Session replay/ }).click()
  await page.getByRole('button', { name: 'Go', exact: true }).click()
  await expect(heading(page, 'Install')).toBeVisible()
  await page.getByRole('button', { name: 'Next' }).click()
  await expect(heading(page, 'Set up your configuration')).toBeVisible()
  await checkPage('onboarding-configure')
  await page.getByRole('button', { name: 'Next' }).click()
  await expect(heading(page, 'Invite teammates')).toBeVisible()
  await page.goBack()
  await expect(heading(page, 'Set up your configuration')).toBeVisible()
  await page.goto('/project/2/onboarding?step=finish')
  await expect(page.getByRole('list', { name: 'Quick start' }).first()).toBeVisible()
  await checkPage('onboarding-finish')
})

test('data that does not load can be asked for again', async ({ page, checkPage }) => {
  await page.route('**/personal_api_keys/', (route) =>
    route.fulfill({ status: 500, json: { code: 'error', detail: 'A server error occurred.' } }),
  )
  await page.goto(settings('api-keys'))
  await expect(page.getByRole('alert')).toContainText('A server error occurred.')
  await checkPage('settings-error')
  await page.unroute('**/personal_api_keys/')
  await page.getByRole('button', { name: 'Try again' }).click()
  await expect(page.getByRole('button', { name: 'Nightly export', exact: true })).toBeVisible()
})
