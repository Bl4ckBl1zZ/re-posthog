import { expect, test } from './fixtures'

test('warnings of the ingestion', async ({ page, checkPage }) => {
  await page.goto('/project/1/data-management/ingestion-warnings')
  await expect(page.getByRole('row')).toHaveCount(4)
  await checkPage('ingestion-warnings')
  await page.getByRole('row', { name: /Merge refused/ }).getByRole('button').first().click()
  await expect(page.getByText('Last example')).toBeVisible()
  await checkPage('ingestion-warning-open')
})
