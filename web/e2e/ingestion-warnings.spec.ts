import { expect, test } from './fixtures'

test('warnings of the ingestion', async ({ page, checkPage }) => {
  await page.goto('/project/1/data-management/ingestion-warnings')
  await expect(page.getByRole('article')).toHaveCount(3)
  await page.getByText('Last example').first().click()
  await checkPage('ingestion-warnings')
})
