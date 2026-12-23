import { expect, test } from './fixtures'

test('cohorts', async ({ page, checkPage }) => {
  await page.goto('/project/1/cohorts')
  await expect(page.getByRole('link', { name: 'Trial users' })).toBeVisible()
  await checkPage('cohorts')
  await page.getByRole('link', { name: 'Trial users' }).click()
  await expect(page.getByRole('region', { name: 'Group 2' }).getByText('Signed up')).toBeVisible()
  await expect(page.getByRole('cell', { name: 'ada@example.com' })).toBeVisible()
  await checkPage('cohort')
})

test('new cohort from a list', async ({ page, checkPage }) => {
  await page.goto('/project/1/cohorts/new')
  await page.getByLabel('Name').fill('Beta')
  await checkPage('cohort-new')
  await page.getByRole('radio', { name: 'From a list' }).click()
  await page.getByLabel('CSV file').setInputFiles({ name: 'list.csv', mimeType: 'text/csv', buffer: Buffer.from('a\nb\n') })
  await checkPage('cohort-new-list')
  await page.getByRole('button', { name: 'Create cohort' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Beta' })).toBeVisible()
  await checkPage('cohort-static')
})

test('actions', async ({ page, checkPage }) => {
  await page.goto('/project/1/actions')
  await expect(page.getByRole('link', { name: 'Checkout started' })).toBeVisible()
  await checkPage('actions')
  await page.getByRole('link', { name: 'Checkout started' }).click()
  await expect(page.getByRole('textbox', { name: 'Text of the element' })).toHaveValue('Buy now')
  await checkPage('action')
})
