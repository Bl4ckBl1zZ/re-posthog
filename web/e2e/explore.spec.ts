import { expect, test } from './fixtures'

const url = '/project/1/activity/explore'

test('lists events and opens one below its row', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('cell', { name: 'user-', exact: false }).first()).toBeVisible()
  await checkPage('events')
  await page.getByRole('button', { name: 'Show more' }).nth(1).click()
  await expect(page.getByRole('table', { name: 'Properties of the event' })).toBeVisible()
  await checkPage('events-details')
  await page.getByRole('button', { name: 'Show less' }).click()
  await expect(page.getByRole('tab', { name: 'Metadata' })).toHaveCount(0)
})

test('filters, and the menu of a column', async ({ page, checkPage }) => {
  await page.goto(url)
  await page.getByRole('combobox', { name: 'Event or action' }).click()
  await page.getByRole('option', { name: 'order placed' }).click()
  await expect(page).toHaveURL(/event=order/)
  await expect(page.getByRole('cell', { name: 'Pageview' })).toHaveCount(0)
  await page.getByRole('columnheader', { name: 'Library' }).getByRole('button').click()
  await checkPage('events-column-menu')
  await page.getByRole('menuitem', { name: 'Remove column' }).click()
  await expect(page.getByRole('columnheader', { name: 'Library' })).toHaveCount(0)
  await page.goBack()
  await expect(page.getByRole('columnheader', { name: 'Library' })).toBeAttached()
})

test('chooses columns', async ({ page, checkPage }) => {
  await page.goto(url)
  await page.getByRole('button', { name: 'Configure columns' }).click()
  const dialog = page.getByRole('dialog', { name: 'Configure columns' })
  await dialog.getByRole('option', { name: 'amount' }).click()
  await expect(dialog.getByRole('button', { name: 'Move amount', exact: true })).toBeVisible()
  await checkPage('events-columns')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(page.getByRole('columnheader', { name: 'amount' })).toBeAttached()
  await page.reload()
  await expect(page.getByRole('columnheader', { name: 'amount' })).toBeAttached()
})

test('saves a view and goes back to it', async ({ page }) => {
  await page.goto(`${url}?event=order%20placed`)
  await page.getByRole('button', { name: 'Views' }).click()
  await page.getByRole('menuitem', { name: 'Create new view…' }).click()
  await page.getByRole('textbox', { name: 'Name' }).fill('Orders')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await page.getByRole('button', { name: 'Orders' }).click()
  await page.getByRole('menuitem', { name: 'Standard view' }).click()
  await expect(page).not.toHaveURL(/event=order/)
})

test('exports', async ({ page }) => {
  await page.goto(url)
  for (const [kind, format, file] of [
    ['Export current columns', 'CSV', 'Events.csv'],
    ['Export all columns', 'JSON', 'Events.json'],
  ] as const) {
    await page.getByRole('button', { name: 'Export' }).click()
    await page.getByRole('menuitem', { name: kind }).click()
    const waiting = page.waitForEvent('download')
    await page.getByRole('menuitem', { name: format }).click()
    expect((await waiting).suggestedFilename()).toBe(file)
  }
})
