import { DEMO, sqlData } from '@/features/sql/mock'

import { expect, test } from './fixtures'

const at = (sql: string) => `/project/1/sql?q=${encodeURIComponent(sql)}`

test('writes a query with suggestions, and runs it', async ({ page, checkPage }) => {
  await page.goto('/project/1/sql')
  const editor = page.getByRole('textbox', { name: 'SQL' })
  await editor.click()
  await page.keyboard.type('SELECT dist')
  await page.getByRole('option', { name: /distinct_id/ }).click()
  await expect(editor).toContainText('SELECT distinct_id')
  await page.keyboard.type(', evnt')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('button', { name: 'Line 1, column 21' })).toBeVisible()
  await expect(page.locator('.cm-problem')).toHaveText('evnt')
  await checkPage('sql-mistake')
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.type(DEMO.top)
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+Enter')
  await expect(page.getByRole('cell', { name: 'order placed' })).toBeVisible()
  await checkPage('sql-table')
  await page.getByRole('button', { name: 'Open row 2' }).click()
  await expect(page.getByRole('dialog', { name: 'Row 2' })).toContainText('1800')
  await checkPage('sql-row')
})

test('the tables write their names into the text', async ({ page, checkPage }) => {
  await page.goto('/project/1/sql')
  const button = page.getByRole('button', { name: 'Tables and history' })
  if ((await button.getAttribute('aria-expanded')) === 'false') await button.click()
  await page.getByRole('button', { name: 'Show what is in events' }).click()
  await page.getByRole('button', { name: 'Show what is in properties' }).click()
  await page.getByRole('button', { name: 'Show what is in person', exact: true }).click()
  await checkPage('sql-tables')
  await page.getByRole('button', { name: '$browser' }).click()
  await expect(page.getByRole('textbox', { name: 'SQL' })).toContainText('properties.$browser')
})

test('charts', async ({ page, checkPage }) => {
  await page.goto(at(DEMO.daily))
  await page.getByRole('button', { name: 'Run', exact: true }).click()
  await expect(page.getByText('42 rows')).toBeVisible()
  for (const [name, file] of [['Line chart', 'line'], ['Stacked bars', 'stacked'], ['Pie chart', 'pie'], ['Number', 'number']] as const) {
    await page.getByRole('combobox', { name: 'Show as' }).click()
    await page.getByRole('option', { name, exact: true }).click()
    await expect(page.getByRole('listbox')).toHaveCount(0)
    await checkPage(`sql-${file}`)
  }
})

test('variables, filters and saving', async ({ page, world, checkPage }) => {
  await page.goto(at(`${DEMO.variable} -- {filters}\nAND {filters}`))
  await page.getByLabel('Event name').fill('order placed')
  await page.getByRole('button', { name: 'Add filter' }).click()
  await page.getByRole('option', { name: '$browser' }).click()
  await page.keyboard.press('Escape')
  await checkPage('sql-filters')
  await page.getByRole('button', { name: 'Save as insight' }).click()
  await checkPage('sql-save')
  await page.getByLabel('Name', { exact: true }).fill('Orders')
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
  await expect(page.getByRole('button', { name: 'Close Orders' })).toBeVisible()
  expect(sqlData(world).insights.filter(({ name }) => name === 'Orders')).toHaveLength(1)
  await page.reload()
  await expect(page.getByRole('button', { name: 'Close Orders' })).toBeVisible()
  await expect(page.getByLabel('Event name')).toHaveValue('order placed')
})
