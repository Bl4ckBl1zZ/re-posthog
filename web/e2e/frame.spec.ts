import type { Page } from '@playwright/test'

import { TEST_PASSWORD } from '@/testing/world'

import { expect, test } from './fixtures'

const STUBS = ['home', 'dashboard', 'insights', 'sql', 'annotations', 'persons', 'cohorts', 'replay', 'feature_flags']

const heading = (page: Page, name: string) => page.getByRole('heading', { level: 1, name })
const isNarrow = (page: Page) => (page.viewportSize()?.width ?? 0) < 768

/** The sidebar, which is a drawer on small screens. */
async function openNavigation(page: Page) {
  if (isNarrow(page)) await page.getByRole('button', { name: 'Open navigation' }).click()
}

for (const path of STUBS) {
  test(`page ${path}`, async ({ page, checkPage }) => {
    await page.goto(`/project/1/${path}`)
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    await checkPage(`page-${path}`)
  })
}

test('go to another page and see where you are', async ({ page, checkPage }) => {
  await page.goto('/')
  await expect(heading(page, 'Home')).toBeVisible()
  await openNavigation(page)
  const link = page.getByRole('link', { name: 'Persons' })
  await expect(link).toBeVisible()
  await checkPage('navigation')
  await link.click()
  await expect(heading(page, 'Persons')).toBeVisible()
  await expect(page).toHaveTitle('Persons · Analytics')
  if (isNarrow(page)) await expect(page.getByRole('dialog')).toHaveCount(0)
  else await expect(link).toHaveAttribute('aria-current', 'page')
})

test('change environment, project and organisation', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights')
  const switcher = page.getByRole('button', { name: /Change project/ })
  await switcher.click()
  await checkPage('switcher')
  await page.getByRole('option', { name: 'Staging' }).click()
  await expect(page).toHaveURL(/\/project\/3\//)
  await expect(switcher).toContainText('Staging')

  await switcher.click()
  await page.getByRole('option', { name: 'Mobile app' }).click()
  await expect(page).toHaveURL(/\/project\/2\/settings\/install$/)

  await switcher.click()
  // This project has one environment, so there is nothing to choose.
  await expect(page.getByRole('option', { name: 'Side project' })).toBeVisible()
  await expect(page.getByText('Environment', { exact: true })).toHaveCount(0)
  await page.getByRole('option', { name: 'Side project' }).click()
  await expect(page).toHaveURL(/\/project\/7\//)
  await expect(switcher).toContainText('Weather bot')
})

test('a link into another organisation works', async ({ page }) => {
  await page.goto('/project/7/cohorts')
  await expect(heading(page, 'Cohorts')).toBeVisible()
  await expect(page.getByRole('button', { name: /Change project/ })).toContainText('Weather bot')
})

test('a link without a project opens in the last one', async ({ page }) => {
  await page.goto('/insights?a=1')
  await expect(heading(page, 'Insights')).toBeVisible()
  await expect(page).toHaveURL(/\/project\/1\/insights\?a=1$/)
})

test('a project without access looks like one that does not exist', async ({ page, checkPage }) => {
  for (const path of ['/project/999/insights', '/project/abc', '/nowhere']) {
    await page.goto(path)
    await expect(page.getByText('Page not found', { exact: true })).toBeVisible()
  }
  await checkPage('not-found')
  await page.goto('/project/1/nothing/here')
  await expect(page.getByText('Page not found', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: /Change project/ })).toBeVisible()
  await checkPage('not-found-in-project')
})

test('command palette', async ({ page, checkPage }) => {
  await page.goto('/project/1/dashboard')
  await expect(heading(page, 'Dashboards')).toBeVisible()
  await page.keyboard.press('ControlOrMeta+k')
  await expect(page.getByRole('option', { name: 'Persons' })).toBeVisible()
  await checkPage('palette')
  await page.keyboard.type('two factor')
  await expect(page.getByRole('option')).toHaveCount(2)
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await expect(heading(page, 'Sign-in and sessions')).toBeVisible()
  await page.keyboard.press('ControlOrMeta+k')
  await expect(page.getByRole('combobox')).toBeFocused()
  await page.keyboard.type('zzz')
  await expect(page.getByText('Nothing matches “zzz”.')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('theme is kept', async ({ page, checkPage }, { project }) => {
  const other = project.name.startsWith('dark') ? 'Light' : 'Dark'
  await page.goto('/project/1/dashboard')
  await openNavigation(page)
  await page.getByRole('button', { name: /Account/ }).click()
  await checkPage('account-menu')
  await page.getByRole('menuitemradio', { name: other }).click()
  const scheme = () => page.evaluate(() => getComputedStyle(document.documentElement).colorScheme)
  expect(await scheme()).toBe(other.toLowerCase())
  await page.reload()
  expect(await scheme()).toBe(other.toLowerCase())
})

test('sign out', async ({ page }) => {
  await page.goto('/project/1/dashboard')
  await openNavigation(page)
  await page.getByRole('button', { name: /Account/ }).click()
  await page.getByRole('menuitem', { name: 'Sign out' }).click()
  await expect(heading(page, 'Sign in')).toBeVisible()
  await page.goto('/project/1/dashboard')
  await expect(heading(page, 'Sign in')).toBeVisible()
})

test('a session that ends in the middle asks over the page, also over a dialog', async ({ page, world, checkPage }) => {
  await page.goto('/project/1/settings/api-keys')
  await page.getByRole('button', { name: 'New key' }).click()
  await page.getByLabel('Name').fill('Nightly import')
  world.signedIn = false
  await page.getByRole('button', { name: 'Create key' }).click()
  const again = page.getByRole('dialog', { name: 'Sign in again' })
  await expect(again.getByLabel('E-mail')).toHaveValue('robin@example.com')
  await expect(again.getByLabel('Password', { exact: true })).toBeFocused()
  await checkPage('signed-out')
  await page.keyboard.type(TEST_PASSWORD)
  await page.keyboard.press('Enter')
  await expect(again).toHaveCount(0)
  await expect(page.getByText(/value_shown_once/)).toBeVisible()
  await page.getByRole('button', { name: 'I have copied it' }).click()
  await expect(page.getByRole('cell', { name: 'Nightly import', exact: true })).toBeVisible()
})

test('pointing at links writes nothing', async ({ page, world }) => {
  await page.clock.install()
  await page.goto('/project/1/dashboard')
  await expect(heading(page, 'Dashboards')).toBeVisible()
  // The person has gone to another project in another tab, and comes back to this one.
  world.teamId = 3
  await page.clock.fastForward('02:00')
  const known = page.waitForResponse('**/api/users/@me/')
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })))
  await known
  await openNavigation(page)
  world.requests = []
  for (const name of ['Persons', 'Cohorts', 'Settings']) await page.getByRole('link', { name }).hover()
  await page.clock.runFor(1000)
  await page.waitForTimeout(300)
  expect(world.requests.filter(({ method }) => method !== 'GET')).toEqual([])
})

test('many projects with long names', async ({ page, world, checkPage }) => {
  const [first] = world.organizations
  for (let id = 100; first && id < 160; id++) {
    const name = `${id === 100 ? 'An extraordinarily long name of a project that somebody chose' : 'Project number'} ${id}`
    const team = { id, project_id: id, name: 'Default', api_token: `phc_${id}`, timezone: 'UTC', test_account_filters_default_checked: false }
    first.projects.push({ id, name, is_private: false, effective_membership_level: 15, environments: [team] })
    first.teams.push(team)
  }
  await page.goto('/project/1/insights')
  await page.getByRole('button', { name: /Change project/ }).click()
  await expect(page.getByRole('combobox', { name: 'Search projects' })).toBeFocused()
  await checkPage('switcher-many')
  await page.keyboard.type('number 142')
  await expect(page.getByRole('option')).toHaveCount(1)
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(/\/project\/142\//)
})

test('the keyboard can skip the navigation', async ({ page }) => {
  await page.goto('/project/1/dashboard')
  await expect(heading(page, 'Dashboards')).toBeVisible()
  await page.keyboard.press('Tab')
  await expect(page.getByRole('link', { name: 'Skip to content' })).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.locator('main')).toBeFocused()
})

test.describe('error page', () => {
  test.use({ allowErrors: true })

  test('a server that does not answer', async ({ page, checkPage }) => {
    await page.route('**/api/users/@me/', (route) =>
      route.fulfill({ status: 500, json: { code: 'error', detail: 'A server error occurred.' } }),
    )
    await page.goto('/project/1/dashboard')
    await expect(page.getByRole('alert')).toContainText('A server error occurred.')
    await checkPage('server-error')
    await page.unroute('**/api/users/@me/')
    await page.getByRole('button', { name: 'Try again' }).click()
    await expect(heading(page, 'Dashboards')).toBeVisible()
  })
})
