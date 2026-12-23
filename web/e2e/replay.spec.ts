import { expect, test } from './fixtures'

const url = '/project/1/replay'

test('list with filters', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByText('visitor-1001')).toBeVisible()
  await checkPage('replay')
  await page.getByRole('button', { name: 'Filters' }).click()
  await checkPage('replay-filters')
})

// The check for accessibility tries to run scripts in the recorded page, and the browser reports each.
test.describe(() => {
  test.use({ allowErrors: true })

  test('plays, skips inactivity and follows', async ({ page, checkPage }) => {
    await page.goto(`${url}/session-0`)
    const frame = page.frameLocator('iframe[title="Recorded page"]')
    await expect(frame.getByText('Beans of the month')).toBeVisible()
    const position = page.getByRole('slider', { name: 'Position' })
    await checkPage('replay-player')
    await page.getByLabel('Speed').selectOption('4')
    await page.getByRole('button', { name: 'Play', exact: true }).click()
    // Half a minute without use is left out.
    await expect(frame.getByText('Something went wrong')).toBeVisible({ timeout: 10_000 })
    await expect(page.getByRole('button', { name: 'Play again' })).toBeVisible({ timeout: 10_000 })

    await page.getByRole('tab', { name: /Console/ }).click()
    await page.getByRole('button', { name: /Basket opened/ }).click()
    await expect(frame.getByText('Order now')).toBeVisible()
    await expect.poll(async () => Number(await position.inputValue())).toBeLessThan(40_000)
    await checkPage('replay-console')
    await page.getByRole('tab', { name: /Network/ }).click()
    await expect(page.getByRole('button', { name: /POST \/api\/orders/ })).toBeVisible()
    await page.getByRole('tab', { name: 'Person' }).click()
    await expect(page.getByRole('link', { name: 'All recordings of this person' })).toBeVisible()
    await checkPage('replay-person')
  })
})

test('a link opens at its time, and keys work', async ({ page }) => {
  await page.goto(`${url}/session-0?t=50`)
  const frame = page.frameLocator('iframe[title="Recorded page"]')
  await expect(frame.getByText('Something went wrong')).toBeVisible()
  const position = page.getByRole('slider', { name: 'Position' })
  await expect(position).toHaveValue('50000')
  await page.keyboard.press('ArrowLeft')
  await expect(position).toHaveValue('45000')
  await expect(frame.getByText('Order now')).toBeVisible()
  await page.keyboard.press('Space')
  await expect(page.getByRole('button', { name: 'Pause', exact: true })).toBeVisible()
})

test('playlists and settings', async ({ page, checkPage }) => {
  await page.goto(`${url}/session-3`)
  await page.getByRole('button', { name: 'Add to playlist' }).click()
  await page.getByRole('menuitem', { name: 'Broken checkouts' }).click()
  await expect(page.getByText('Added to Broken checkouts')).toBeVisible()
  await page.goto(`${url}/playlists/pl-errors`)
  await expect(page.getByText('visitor-1003')).toBeVisible()
  await checkPage('replay-playlist')
  await page.goto(`${url}/playlists`)
  await checkPage('replay-playlists')
  await page.goto(`${url}/settings`)
  await expect(page.getByRole('switch', { name: 'Record sessions' })).toBeVisible()
  await checkPage('replay-settings')
})

test('a recording that is gone', async ({ page, checkPage }) => {
  await page.goto('/project/1/recordings/none')
  await expect(page.getByRole('heading', { name: 'This recording does not exist' })).toBeVisible()
  await checkPage('replay-gone')
})
