import { expect, test } from './fixtures'

const url = '/project/1/activity/explore'

test('lists events and shows one', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('cell', { name: 'user-', exact: false }).first()).toBeVisible()
  await checkPage('events')
  await page.getByRole('row').nth(2).getByRole('link').click()
  const panel = page.getByRole('dialog')
  await expect(panel.getByRole('list', { name: 'Properties of the event' })).toContainText('$current_url')
  await checkPage('events-details')
  await page.reload()
  await expect(panel).toBeVisible()
  await panel.getByRole('button', { name: 'Close' }).click()
  await expect(page).not.toHaveURL(/open=/)
})

test('filters and columns', async ({ page, checkPage }) => {
  await page.goto(url)
  await page.getByRole('combobox', { name: 'Event', exact: true }).click()
  await page.getByRole('option', { name: 'order placed' }).click()
  await expect(page).toHaveURL(/event=order/)
  await expect(page.getByRole('cell', { name: '$pageview' })).toHaveCount(0)
  await page.getByRole('button', { name: 'Columns' }).click()
  await page.getByRole('combobox', { name: 'Add a property' }).click()
  await page.getByRole('option', { name: 'amount' }).click()
  await checkPage('events-columns')
  await page.getByRole('button', { name: 'Show these columns' }).click()
  await expect(page.getByRole('columnheader', { name: 'amount' })).toBeAttached()
  await page.goBack()
  await expect(page.getByRole('columnheader', { name: 'amount' })).toBeAttached()
})

test('exports', async ({ page }) => {
  await page.goto(url)
  for (const [name, file] of [['CSV with these columns', 'Events.csv'], ['JSON with all properties', 'Events.json']] as const) {
    await page.getByRole('button', { name: 'Export' }).click()
    const waiting = page.waitForEvent('download')
    await page.getByRole('menuitem', { name }).click()
    expect((await waiting).suggestedFilename()).toBe(file)
  }
})
