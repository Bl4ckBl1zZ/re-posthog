import { expect, test } from './fixtures'

test('series are edited with the keyboard and by pointer', async ({ page, checkPage }) => {
  await page.goto('/gallery/pickers')
  const series = async () => JSON.parse((await page.getByTestId('series').textContent()) ?? '[]') as Record<string, unknown>[]
  await page.getByRole('button', { name: 'More for B' }).click()
  await checkPage('series-menu')
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  // The box has the focus, also after the menu has given it back.
  await expect(page.getByRole('textbox', { name: 'Name of B' })).toBeFocused()
  await page.keyboard.type('Basket')
  expect((await series())[1]).toMatchObject({ custom_name: 'Basket', event: 'order placed' })

  await page.getByRole('button', { name: 'Add series' }).press('Enter')
  await expect(page.getByRole('option', { name: 'Signed up' })).toBeVisible()
  await checkPage('event-picker')
  await page.keyboard.type('signed')
  await expect(page.getByRole('option', { name: 'Signed up' })).toBeVisible()
  await page.keyboard.press('Enter')
  expect((await series()).at(-1)).toEqual({ kind: 'ActionsNode', id: 32, name: 'Signed up' })
  await page.getByRole('combobox', { name: 'Count of E' }).click()
  await checkPage('math-picker')
})

test('a row is a link, and buttons in it still work', async ({ page }) => {
  await page.goto('/gallery/data')
  const row = page.getByRole('row', { name: /Person 2/ })
  const address = () => page.evaluate(() => document.body.dataset.address)
  await row.getByRole('button', { name: 'Details of Person 2' }).click()
  await expect(page.getByRole('dialog', { name: 'Person 2' })).toBeVisible()
  expect(await address()).toBe('/')
  await page.getByRole('button', { name: 'Close' }).click()
  // Beside the name, where only the row is.
  await row.click({ position: { x: 150, y: 5 } })
  await expect.poll(address).toBe('/project/1/persons')
})

test('more rows', async ({ page }) => {
  await page.goto('/gallery/data')
  await expect(page.getByText('The first 4 rows')).toBeVisible()
  await page.getByRole('button', { name: 'Load more' }).click()
  await page.getByRole('button', { name: 'Load more' }).click()
  await expect(page.getByText('All 12 rows')).toBeVisible()
  await expect(page.getByRole('row', { name: /Person 12/ })).toBeVisible()
})

test('the side panel leaves the page usable on wide screens', async ({ page, checkPage }) => {
  await page.goto('/gallery/data')
  const opener = page.getByRole('button', { name: 'Details of Person 1' })
  await opener.click()
  const panel = page.getByRole('dialog')
  await expect(panel).toHaveAccessibleName('Person 1')
  await expect(panel).toBeFocused()
  await checkPage('side-panel')
  if ((page.viewportSize()?.width ?? 0) > 1000) {
    await page.getByRole('row', { name: /Person 3/ }).getByRole('button').press('Enter')
    await expect(panel).toHaveAccessibleName('Person 3')
    await panel.focus()
  }
  await page.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)
})

test.describe('a fault', () => {
  test.use({ allowErrors: true })
  test('stays in its panel', async ({ page, checkPage }) => {
    await page.goto('/gallery/data')
    await page.getByRole('button', { name: 'Break this panel' }).click()
    await expect(page.getByText('This part does not work')).toBeVisible()
    await expect(page.getByRole('row', { name: /Person 2/ })).toBeVisible()
    await page.getByText('This part does not work').scrollIntoViewIfNeeded()
    await checkPage('panel-fault')
  })
})
