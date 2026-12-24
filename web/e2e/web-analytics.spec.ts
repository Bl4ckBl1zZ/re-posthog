import { expect, test } from './fixtures'

test('web analytics', async ({ page, checkPage }) => {
  await page.goto('/project/1/web')
  // Tiles ask for their numbers when someone scrolls to them.
  for (const name of ['Paths', 'Channels', 'Device types', 'World map', 'Error tracking', 'Retention', 'Active hours', 'Goals', 'Session replay', 'Frustrating pages']) {
    await page.getByRole('heading', { name, exact: true }).scrollIntoViewIfNeeded()
  }
  await expect(page.getByRole('table', { name: 'Goals' })).toBeVisible()
  await expect(page.getByRole('table', { name: 'Paths' })).toBeVisible()
  await expect(page.getByText('Calculating…')).toHaveCount(0)
  await checkPage('web-overview')
  await page.getByRole('button', { name: 'Show more: Paths' }).click()
  await expect(page.getByRole('dialog', { name: 'Paths' }).getByRole('table')).toBeVisible()
  await checkPage('web-large-view')
  await page.keyboard.press('Escape')
  const tabs = page.getByRole('navigation', { name: 'Web analytics' })
  await tabs.getByRole('link', { name: 'Web vitals' }).click()
  await expect(page.getByText('Needs improvements').first()).toBeVisible()
  await checkPage('web-vitals')
  await tabs.getByRole('link', { name: 'Page reports' }).click()
  await expect(page.getByRole('heading', { name: 'Select a page to analyze' })).toBeVisible()
  await checkPage('web-report-empty')
  await page.goto('/project/1/web/page-reports?url=example.com%2Fpricing')
  await page.getByRole('heading', { name: 'Channels', exact: true }).scrollIntoViewIfNeeded()
  await expect(page.getByRole('table', { name: 'Channels' })).toBeVisible()
  await checkPage('web-report')
  await tabs.getByRole('link', { name: 'Live', exact: true }).click()
  await expect(page.getByRole('listitem').filter({ hasText: 'Germany' }).first()).toBeVisible()
  await checkPage('web-live')
  await tabs.getByRole('link', { name: 'Sessions', exact: true }).click()
  await expect(page.getByRole('table', { name: 'Sessions' }).getByRole('button', { name: 'ada@example.com', exact: true })).toBeVisible()
  await checkPage('web-sessions')
  await tabs.getByRole('link', { name: /^Installation Health/ }).click()
  await expect(page.getByText('6 of 7 checks passed')).toBeVisible()
  await checkPage('web-health')
  await page.goto('/project/1/web/session-attribution-explorer')
  await expect(page.getByRole('cell', { name: 'Organic Search' })).toBeVisible()
  await checkPage('web-attribution')
})

test('a click on a value filters, and Back undoes it', async ({ page }) => {
  await page.goto('/project/1/web')
  await page.getByRole('heading', { name: 'Channels', exact: true }).scrollIntoViewIfNeeded()
  await page.getByRole('button', { name: 'Organic Search' }).click()
  await expect(page).toHaveURL(/channel_type/)
  await expect(page.getByRole('table', { name: 'Referrers' })).toBeVisible()
  await page.goBack()
  await expect(page).not.toHaveURL(/channel_type/)
  await expect(page.getByRole('table', { name: 'Channels' })).toBeVisible()
})

test('the tabs fit a phone, also when the installation needs attention', async ({ page, checkPage }) => {
  // No event has arrived, which is urgent.
  await page.route('**/query/', async (route) => {
    const body = route.request().postDataJSON() as { query?: { tags?: { name?: string } } } | null
    if (body?.query?.tags?.name !== 'health') return route.fallback()
    const answer = await route.fetch()
    await route.fulfill({ response: answer, json: { ...((await answer.json()) as object), results: [[0, 0, 0, 0, 0, 0]] } })
  })
  await page.goto('/project/1/web')
  await expect(page.getByRole('link', { name: /Needs attention/ })).toBeAttached()
  await checkPage('web-attention')
})
