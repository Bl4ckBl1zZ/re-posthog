import { expect, test } from './fixtures'

const url = '/project/1/activity/live'

test('events arrive and can be opened', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('main').getByText('Live', { exact: true }).first()).toBeVisible()
  const counter = page.getByText(/events since/)
  await expect(counter).toHaveText(/^4\d events/)
  await checkPage('live')
  // A cell that is too narrow for its button shows dots beside it.
  const menu = page.getByRole('cell').filter({ has: page.getByRole('button', { name: 'More', exact: true }) }).first()
  expect(await menu.evaluate((cell) => cell.scrollWidth - cell.clientWidth)).toBeLessThanOrEqual(0)
  const before = await counter.textContent()
  await expect(counter).not.toHaveText(before ?? '')

  await page.getByRole('button', { name: 'Pause' }).click()
  await expect(page.getByText('Paused', { exact: true })).toBeVisible()
  // What had arrived already is drawn a moment later.
  await page.waitForTimeout(400)
  const paused = await counter.textContent()
  await page.waitForTimeout(1200)
  await expect(counter).toHaveText(paused ?? '')

  await page.getByRole('button', { name: 'order placed' }).first().click()
  const details = page.getByRole('region', { name: 'Details of order placed' })
  await expect(details).toContainText('"$browser": "Chrome"')
  await details.scrollIntoViewIfNeeded()
  await checkPage('live-details')
  await details.getByRole('button', { name: 'Close details' }).click()
  await expect(details).toHaveCount(0)
})

test('filters are in the address', async ({ page }) => {
  await page.goto(url)
  await page.getByRole('combobox', { name: 'Event' }).click()
  await page.getByRole('option', { name: 'order placed' }).click()
  await expect(page).toHaveURL(/event=order/)
  await expect(page.getByRole('button', { name: 'order placed' }).first()).toBeVisible()
  await expect(page.getByRole('button', { name: 'Pageview', exact: true })).toHaveCount(0)
  await page.reload()
  await expect(page.getByRole('combobox', { name: 'Event' })).toContainText('order placed')
})

test('waiting for the first event', async ({ page, checkPage }) => {
  await page.goto(`${url}?event=never`)
  await expect(page.getByText('Waiting for events…')).toBeVisible()
  await checkPage('live-empty')
})

test('a stream that is refused', async ({ page, checkPage }) => {
  await page.route('**/live_events/**', (route) =>
    route.fulfill({ status: 403, json: { code: 'permission_denied', detail: 'You do not have permission to do this.' } }),
  )
  await page.goto(url)
  await expect(page.getByRole('alert')).toContainText('You do not have permission to do this.')
  await checkPage('live-refused')
})

test('times are in the zone of the project', async ({ page, world }) => {
  const team = world.organizations[0]?.teams[0]
  if (team) team.timezone = 'Asia/Tokyo'
  // Few events, so that the one from 13:00:05 in UTC stays among the rows that are drawn.
  await page.goto(`${url}?person=user-12`)
  await page.getByRole('table', { name: 'Live events' }).getByRole('button', { name: /pageleave/i }).first().click()
  await expect(page.getByText('2026-12-22 22:00:05')).toBeVisible()
})

test('a filter that looks like a number is kept', async ({ page }) => {
  await page.goto(url)
  await page.getByRole('textbox', { name: 'Distinct ID' }).fill('12345678901234567890')
  await expect(page).toHaveURL(/person=12345678901234567890/)
  await page.reload()
  await expect(page.getByRole('textbox', { name: 'Distinct ID' })).toHaveValue('12345678901234567890')
})
