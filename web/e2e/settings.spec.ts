import type { Page } from '@playwright/test'

import { TEST_CODE, TEST_PASSWORD } from '@/testing/world'

import { expect, test } from './fixtures'

const settings = (section: string) => `/project/1/settings/${section}`
const heading = (page: Page, name: string) => page.getByRole('heading', { level: 1, name })

test.beforeEach(({ context, baseURL }) =>
  context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: baseURL ?? '' }),
)

test('project settings', async ({ page, checkPage }) => {
  await page.goto(settings('project'))
  await expect(page.getByLabel('Name')).toHaveValue('Web shop')
  await checkPage('settings-project')
  await page.getByLabel('Name').fill('Shop')
  await page.getByRole('combobox', { name: 'Time zone' }).click()
  await page.keyboard.type('new york')
  await page.getByRole('option', { name: 'America/New York' }).click()
  await page.getByLabel('Web addresses of your app').fill('shop.example.com')
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.getByText('Each address must start with http:// or https://.')).toBeVisible()
  await page.getByLabel('Web addresses of your app').fill('https://shop.example.com')
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.getByText('Project settings saved')).toBeVisible()
  await expect(page.getByRole('button', { name: /Change project/ })).toContainText('Shop')
  await page.reload()
  await expect(page.getByRole('combobox', { name: 'Time zone' })).toHaveText('America/New York')
})

test('delete a project', async ({ page, checkPage }) => {
  await page.goto('/project/2/settings/project')
  await page.getByRole('button', { name: 'Delete project' }).click()
  const dialog = page.getByRole('alertdialog')
  await expect(dialog.getByRole('button', { name: 'Delete project' })).toBeDisabled()
  await dialog.getByRole('textbox').fill('Mobile app')
  await checkPage('delete-project')
  await dialog.getByRole('button', { name: 'Delete project' }).click()
  await expect(heading(page, 'Dashboards')).toBeVisible()
  await page.goto('/project/2/dashboard')
  await expect(page.getByText('Page not found', { exact: true })).toBeVisible()
})

test('token and snippets', async ({ page, checkPage, baseURL }) => {
  await page.goto(settings('install'))
  await expect(page.getByText('Receiving events')).toBeVisible()
  await expect(page.getByRole('region', { name: 'Add this inside' })).toContainText(`${baseURL}/static/array.js`)
  await checkPage('settings-install')
  await page.getByRole('tab', { name: 'Python' }).click()
  await expect(page.getByRole('region', { name: 'Send an event' })).toContainText('phc_test0001')
  await checkPage('settings-install-python')
  await page.getByRole('button', { name: 'Copy token' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^phc_test0001/)
  await page.getByRole('button', { name: 'Replace token' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Replace token' }).click()
  await expect(page.getByText('The project has a new token')).toBeVisible()
  await expect(page.getByRole('region', { name: 'Send an event' })).toContainText('phc_new')
})

test('personal keys are shown once', async ({ page, checkPage }) => {
  await page.goto(settings('api-keys'))
  await expect(page.getByRole('cell', { name: 'Nightly export', exact: true })).toBeVisible()
  await checkPage('settings-api-keys')
  await page.getByRole('button', { name: 'New key' }).click()
  await page.getByLabel('Name').fill('Reports')
  await page.getByRole('combobox', { name: 'Access', exact: true }).click()
  await page.getByRole('option', { name: /Limited/ }).click()
  await expect(page.getByRole('button', { name: 'Create key' })).toBeDisabled()
  await page.getByRole('combobox', { name: 'Access to Cohorts' }).click()
  await page.getByRole('option', { name: 'Read', exact: true }).click()
  await checkPage('key-create')
  await page.getByRole('button', { name: 'Create key' }).click()
  await expect(page.getByText(/^phx_example_value/)).toBeVisible()
  await checkPage('key-created')
  await page.getByRole('button', { name: 'I have copied it' }).click()
  await expect(page.getByText(/^phx_example_value/)).toHaveCount(0)
  await expect(page.getByRole('cell', { name: 'Cohorts (read)', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Delete Reports' }).click()
  await page.getByRole('button', { name: 'Delete key' }).click()
  await expect(page.getByRole('cell', { name: 'Reports', exact: true })).toHaveCount(0)
})

test('server keys', async ({ page, checkPage, world }) => {
  await page.goto(settings('server-keys'))
  await expect(page.getByText('No keys yet')).toBeVisible()
  await checkPage('settings-server-keys')
  await page.getByRole('button', { name: 'New key' }).click()
  await page.getByLabel('Name').fill('Backend')
  await page.getByRole('button', { name: 'Create key' }).click()
  await expect(page.getByText(/^phs_example_value/)).toBeVisible()
  await page.getByRole('button', { name: 'I have copied it' }).click()
  await expect(page.getByRole('cell', { name: 'Feature flags (read)', exact: true })).toBeVisible()
  const [organization] = world.organizations
  if (organization) organization.membership_level = 1
  await page.reload()
  await expect(page.getByText('Only administrators can see and make server keys.')).toBeVisible()
})

test('organisation', async ({ page, checkPage }) => {
  await page.goto(settings('organization'))
  await page.getByLabel('Name').fill('Northwind Ltd')
  await page.getByRole('switch', { name: 'Everyone needs a second factor' }).click()
  await expect(page.getByText('You have no second factor yet.')).toBeVisible()
  await checkPage('settings-organization')
  await page.getByRole('button', { name: 'Save changes' }).click()
  await expect(page.getByText('Organisation settings saved')).toBeVisible()
})

test('members and invites', async ({ page, checkPage }) => {
  await page.goto(settings('members'))
  await expect(page.getByText('kim@example.com')).toBeVisible()
  await expect(page.getByText('old@example.com')).toBeVisible()
  await checkPage('settings-members')
  await page.getByRole('combobox', { name: 'Role of Alex Placeholder' }).click()
  await page.getByRole('option', { name: /Administrator/ }).click()
  await expect(page.getByText('Alex Placeholder is now administrator')).toBeVisible()

  await page.getByRole('button', { name: 'Invite someone' }).click()
  await page.getByLabel('E-mail').fill('kim@example.com')
  await checkPage('invite-create')
  await page.getByRole('button', { name: 'Create invite' }).click()
  await expect(page.getByText('This person is already a member.')).toBeVisible()
  await page.getByLabel('E-mail').fill('sam@example.com')
  await page.getByRole('button', { name: 'Create invite' }).click()
  await expect(page.getByText(/\/signup\/invite-token$/)).toBeVisible()
  await checkPage('invite-created')
  await page.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByRole('cell', { name: 'sam@example.com', exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Remove Kim Sample' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click()
  await expect(page.getByText('kim@example.com')).toHaveCount(0)
})

test('a member sees settings but cannot change them', async ({ page, checkPage, world }) => {
  const [organization] = world.organizations
  if (organization) organization.membership_level = 1
  await page.goto(settings('project'))
  await expect(page.getByText('Only administrators can change these settings.')).toBeVisible()
  await expect(page.getByLabel('Name')).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Save changes' })).toHaveCount(0)
  await checkPage('settings-project-member')
  await page.goto(settings('members'))
  await expect(page.getByText('kim@example.com')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Invite someone' })).toHaveCount(0)
})

test('account and password', async ({ page, checkPage, world }) => {
  await page.goto(settings('account'))
  await checkPage('settings-account')
  await page.getByLabel('First name').fill('Robyn')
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

test('second factor on and off', async ({ page, checkPage }) => {
  await page.goto(settings('security'))
  await page.getByRole('button', { name: 'Set up second factor' }).click()
  await expect(page.getByRole('img', { name: /QR code/ })).toBeVisible()
  await checkPage('two-factor-setup')
  await page.getByLabel('Code from the app').fill(TEST_CODE)
  await page.getByRole('button', { name: 'Turn on' }).click()
  await page.getByRole('button', { name: 'I have stored them' }).click()
  await expect(page.getByText('10 backup codes left.')).toBeVisible()
  await page.getByRole('button', { name: 'Make new backup codes' }).click()
  await expect(page.getByText('test-code-01')).toBeVisible()
  await page.getByRole('button', { name: 'I have stored them' }).click()
  await page.getByRole('button', { name: 'Turn off' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Turn off' }).click()
  await expect(page.getByRole('button', { name: 'Set up second factor' })).toBeVisible()
})

test('active sessions', async ({ page, checkPage }) => {
  await page.goto(settings('security'))
  await expect(page.getByText('Safari 26 on iOS')).toBeVisible()
  await checkPage('settings-security')
  await page.getByRole('button', { name: 'Sign out Safari 26 on iOS' }).click()
  await expect(page.getByText('Safari 26 on iOS')).toHaveCount(0)
  await page.getByRole('button', { name: 'Sign out everywhere else' }).click()
  await expect(page.getByText('Firefox 146 on Linux')).toHaveCount(0)
  await expect(page.getByText('Chrome 143 on Windows')).toBeVisible()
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
  await expect(page.getByRole('cell', { name: 'Nightly export', exact: true })).toBeVisible()
})
