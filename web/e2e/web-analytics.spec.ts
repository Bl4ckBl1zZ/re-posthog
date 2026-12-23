import { expect, test } from './fixtures'

test('web analytics', async ({ page, checkPage }) => {
  await page.goto('/project/1/web')
  await expect(page.getByRole('table', { name: 'Pages' })).toBeVisible()
  // Tiles ask for their numbers when someone scrolls to them.
  for (const name of ['Sources', 'Devices', 'Geography', 'Goals', 'Retention', 'Active hours']) {
    await page.getByRole('heading', { name, exact: true }).scrollIntoViewIfNeeded()
  }
  await expect(page.getByRole('table', { name: 'Goals' })).toBeVisible()
  await expect(page.getByText('Calculating…')).toHaveCount(0)
  await checkPage('web-overview')
  await page.getByRole('link', { name: 'Live', exact: true }).click()
  await expect(page.getByRole('cell', { name: 'Germany' })).toBeVisible()
  await checkPage('web-live')
  await page.getByRole('link', { name: 'Sessions', exact: true }).click()
  await expect(page.getByRole('link', { name: 'ann@example.com' })).toBeVisible()
  await checkPage('web-sessions')
  await page.getByRole('link', { name: 'Web vitals' }).click()
  await expect(page.getByText('Needs improvement').first()).toBeVisible()
  await checkPage('web-vitals')
  await page.getByRole('link', { name: 'Session attribution' }).click()
  await expect(page.getByRole('cell', { name: 'Organic Search' })).toBeVisible()
  await checkPage('web-attribution')
})
