import { expect, test } from './fixtures'

// People have a cache for the Back button. Playwright turns it off, and its small headless browser has none at all.
test.use({ channel: 'chromium', launchOptions: { ignoreDefaultArgs: ['--disable-back-forward-cache'] } })

test('Back after signing out shows nothing', async ({ page }) => {
  await page.goto('/project/1/settings/members')
  await expect(page.getByText('kim@example.com')).toBeVisible()
  await page.evaluate(() => {
    window.addEventListener('pageshow', ({ persisted }) => {
      if (persisted) sessionStorage.setItem('from-cache', String(document.body.hidden))
    }, { capture: true })
  })
  if ((page.viewportSize()?.width ?? 0) < 768) await page.getByRole('button', { name: 'Open navigation' }).click()
  await page.getByRole('button', { name: /Account/ }).click()
  await page.getByRole('menuitem', { name: 'Sign out' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Sign in' })).toBeVisible()
  await page.goBack()
  await expect(page.getByRole('heading', { level: 1, name: 'Sign in' })).toBeVisible()
  await expect(page.getByText('kim@example.com')).toHaveCount(0)
  // The page did come from the cache, with its content hidden, or this test proves nothing.
  expect(await page.evaluate(() => sessionStorage.getItem('from-cache'))).toBe('true')
})
