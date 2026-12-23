import { expect, test } from './fixtures'

test('every kind of insight is drawn', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights')
  await expect(page.getByRole('link', { name: /Visits per day/ })).toBeVisible()
  await checkPage('insights')
  for (const [number, name] of [
    [1, 'Visits per day'],
    [2, 'From visit to order'],
    [3, 'Who comes back'],
    [4, 'Ways through the shop'],
    [5, 'Stickiness of $pageview'],
    [6, 'New and lost people'],
  ] as const) {
    await page.goto(`/project/1/insights/insight${number}`)
    await expect(page.getByRole('figure', { name })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Download as CSV' })).toBeVisible()
    await checkPage(`insight-${number}`)
  }
})

test('all charts of trends', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights/insight1')
  for (const display of ['Stacked bars', 'Number', 'Ranking', 'Ring', 'Table', 'World map']) {
    await page.getByRole('combobox', { name: 'Chart' }).click()
    await page.getByRole('option', { name: display, exact: true }).click()
    await expect(page.getByRole('combobox', { name: 'Chart' })).toHaveText(display)
    await expect(page.getByRole('button', { name: 'Download as PNG' })).toBeVisible()
    await checkPage(`trends-${display.toLowerCase().replace(' ', '-')}`)
  }
})

test('the persons behind a value', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights/insight3')
  const table = page.getByRole('figure', { name: 'Who comes back' })
  await table.getByRole('button', { name: /%/ }).first().click()
  await expect(page.getByRole('dialog').getByText('ada@example.com')).toBeVisible()
  await checkPage('insight-persons')
})
