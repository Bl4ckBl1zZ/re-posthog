import type { Page } from '@playwright/test'

import { expect, test } from './fixtures'

const STUBS = ['dashboard', 'insights', 'sql', 'annotations', 'persons', 'cohorts', 'replay', 'feature_flags']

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
  await expect(heading(page, 'Dashboards')).toBeVisible()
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
  await page.getByRole('menuitemradio', { name: 'Staging' }).click()
  await expect(page).toHaveURL(/\/project\/3\//)
  await expect(switcher).toContainText('Staging')

  await switcher.click()
  await page.getByRole('menuitemradio', { name: 'Mobile app' }).click()
  await expect(page).toHaveURL(/\/project\/2\/settings\/install$/)

  await switcher.click()
  // This project has one environment, so there is nothing to choose.
  await expect(page.getByText('Environment')).toHaveCount(0)
  await page.getByRole('menuitemradio', { name: 'Side project' }).click()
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

test('a session that ends in the middle leads to the sign-in', async ({ page, world }) => {
  await page.goto('/project/1/dashboard')
  await expect(heading(page, 'Dashboards')).toBeVisible()
  world.signedIn = false
  await openNavigation(page)
  await page.getByRole('link', { name: 'Settings' }).click()
  await expect(heading(page, 'Sign in')).toBeVisible()
  await expect(page).toHaveURL(/next=/)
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
