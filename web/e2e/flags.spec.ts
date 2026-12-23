import { expect, test } from './fixtures'

const url = '/project/1/feature_flags'

test('list, flag and its parts', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('link', { name: /new-checkout/ })).toBeVisible()
  await checkPage('flags')
  await page.getByRole('link', { name: /new-checkout/ }).click()
  await expect(page.getByText(/Fits about/).first()).toBeVisible()
  await checkPage('flag')
  await page.getByRole('tab', { name: 'Usage' }).click()
  await expect(page.getByRole('cell', { name: 'short' })).toBeVisible()
  await expect(page.locator('canvas').first()).toBeVisible()
  await checkPage('flag-usage')
  for (const tab of ['Schedule', 'Code']) {
    await page.getByRole('tab', { name: tab }).click()
    await checkPage(`flag-${tab.toLowerCase()}`)
  }
})

test('repeated change', async ({ page, checkPage }) => {
  await page.goto(`${url}/21?tab=schedule`)
  await expect(page.getByText(/Every week, until/)).toBeVisible()
  await page.getByRole('button', { name: 'Schedule a change' }).click()
  await page.getByRole('combobox', { name: 'Repeat' }).click()
  await page.getByRole('option', { name: /Cron/ }).click()
  await expect(page.getByLabel('Cron expression', { exact: true })).toBeVisible()
  await checkPage('flag-repeat')
})

test('editor', async ({ page, checkPage }) => {
  await page.goto(`${url}/21/edit`)
  await expect(page.getByText(/Fits about/).first()).toBeVisible()
  await checkPage('flag-edit')
})

test('early access', async ({ page, checkPage }) => {
  await page.goto('/project/1/early_access_features')
  await page.getByRole('link', { name: 'New dashboard', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'New dashboard' })).toBeVisible()
  await checkPage('early-access')
})
