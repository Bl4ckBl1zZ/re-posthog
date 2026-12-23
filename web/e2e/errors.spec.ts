import { expect, test } from './fixtures'

const url = '/project/1/error_tracking'

test('from the list of issues to a stack trace', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('link', { name: 'TypeError' })).toBeVisible()
  await checkPage('errors')
  await page.getByRole('link', { name: 'TypeError' }).click()
  await expect(page.getByRole('region', { name: 'Code around line 42' })).toBeVisible()
  await checkPage('errors-issue')
})

test('rules and source maps', async ({ page, checkPage }) => {
  await page.goto(`${url}/rules?kind=suppression_rules`)
  await expect(page.getByText(/Drop 90% of them/)).toBeVisible()
  await checkPage('errors-rules')
  await page.goto(`${url}/source-maps`)
  await expect(page.getByText('This file has no source map.')).toBeVisible()
  await checkPage('errors-source-maps')
})
