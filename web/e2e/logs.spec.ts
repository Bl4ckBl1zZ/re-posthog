import { expect, test } from './fixtures'

test('logs, one log, traces and one trace', async ({ page, checkPage }) => {
  await page.goto('/project/1/logs')
  await expect(page.getByText('The cache is slow')).toBeVisible()
  await checkPage('logs')
  await page.getByRole('table', { name: 'Logs' }).getByRole('button').first().click()
  await expect(page.getByRole('dialog').getByText('payment.provider')).toBeVisible()
  await checkPage('logs-details')

  await page.goto('/project/1/traces')
  await expect(page.getByText('1 failed')).toBeVisible()
  await checkPage('traces')
  await page.getByRole('link', { name: /POST \/checkout/ }).click()
  await expect(page.getByText('charge card')).toBeVisible()
  await checkPage('trace')
  await page.getByRole('button', { name: /^charge card/ }).click()
  await expect(page.getByText('The card was declined')).toBeVisible()
  await checkPage('trace-span')

  await page.goto('/project/1/logs/settings')
  await expect(page.getByLabel('Keep logs for (days)')).toBeVisible()
  await checkPage('logs-settings')
})
