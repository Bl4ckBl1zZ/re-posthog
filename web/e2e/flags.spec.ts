import { expect, test } from './fixtures'

const url = '/project/1/feature_flags'

test('list, flag and its parts', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('link', { name: /new-checkout/ })).toBeVisible()
  await checkPage('flags')
  await page.getByRole('link', { name: /new-checkout/ }).click()
  await expect(page.getByText(/Filters match:/).first()).toBeVisible()
  await checkPage('flag')
  await page.getByRole('tab', { name: 'Usage' }).click()
  await expect(page.getByRole('cell', { name: 'short' })).toBeVisible()
  await expect(page.locator('canvas').first()).toBeVisible()
  await checkPage('flag-usage')
  for (const tab of ['Projects', 'Schedule', 'History', 'User feedback', 'Experiments', 'Testing', 'Code']) {
    await page.getByRole('tab', { name: tab }).click()
    await checkPage(`flag-${tab.toLowerCase().replace(' ', '-')}`)
  }
})

test('repeated change', async ({ page, checkPage }) => {
  await page.goto(`${url}/21?tab=schedule`)
  await expect(page.getByText(/Every Monday at 09:00/)).toBeVisible()
  await expect(page.getByRole('img', { name: /upcoming scheduled changes/ })).toBeVisible()
  await page.getByRole('button', { name: 'Schedule a change' }).click()
  await page.getByRole('combobox', { name: 'Repeats' }).click()
  await page.getByRole('option', { name: /cron/ }).click()
  await expect(page.getByLabel('Cron expression', { exact: true })).toBeVisible()
  await checkPage('flag-repeat')
})

test('editor', async ({ page, checkPage }) => {
  await page.goto(`${url}/21/edit`)
  // Several sets are closed at first.
  await page.getByRole('button', { name: 'Expand all' }).click()
  await expect(page.getByText(/Filters match:/).first()).toBeVisible()
  await checkPage('flag-edit')
})

test('templates, a new flag and the projects', async ({ page, checkPage }) => {
  await page.goto(`${url}/templates`)
  await expect(page.getByRole('link', { name: /Start from scratch/ })).toBeVisible()
  await checkPage('flag-templates')
  await page.getByRole('link', { name: /Multivariate/ }).first().click()
  await expect(page.getByLabel('Flag key')).toHaveValue('multivariate-flag')
  await checkPage('flag-new')
  await page.goto(`${url}?tab=projects`)
  await expect(page.getByRole('link', { name: /^dark-mode/ })).toBeVisible()
  await checkPage('flags-projects')
})

test('early access', async ({ page, checkPage }) => {
  await page.goto('/project/1/early_access_features')
  await expect(page.getByRole('link', { name: /New dashboard/ })).toBeVisible()
  await checkPage('early-access')
  await page.getByRole('link', { name: /New dashboard/ }).click()
  await expect(page.getByRole('tab', { name: 'Opted-In Users (3)' })).toBeVisible()
  await checkPage('early-access-feature')
  await page.getByRole('button', { name: 'Edit', exact: true }).click()
  await checkPage('early-access-edit')
})
