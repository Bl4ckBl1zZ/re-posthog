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
  await expect(page.getByRole('group', { name: 'Row 2' })).toContainText('1800')
  await checkPage('sql-row')
})

test('keys of the editor: find, format, Tab and running a part', async ({ page, checkPage }) => {
  await page.goto(at('select event from (select 1 as evnt) where a = 1'))
  const editor = page.getByRole('textbox', { name: 'SQL' })
  await editor.click()
  await page.keyboard.press('Control+f')
  await page.getByRole('textbox', { name: 'Find' }).fill('select')
  await expect(page.getByText('? of 2')).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(page.getByText(/^[12] of 2$/)).toBeVisible()
  await checkPage('sql-find')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+h')
  await page.getByRole('textbox', { name: 'Find' }).fill('evnt')
  await page.getByRole('textbox', { name: 'Replace' }).fill('total')
  await page.getByRole('button', { name: 'Replace all' }).click()
  await expect(editor).toContainText('1 as total')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Shift+Alt+f')
  await expect(page.locator('.cm-line').first()).toHaveText('select')
  await page.keyboard.press('Control+End')
  await page.keyboard.press('Tab')
  await page.keyboard.type('-- end')
  await expect(page.locator('.cm-line').last()).toContainText('    -- end')
  await editor.click({ button: 'right' })
  await expect(page.getByRole('menuitem', { name: /Run innermost subquery/ })).toBeVisible()
  await checkPage('sql-editor-menu')
})

test('the tables write their names into the text', async ({ page, checkPage }) => {
  await page.goto('/project/1/sql')
  await expect(page.getByRole('textbox', { name: 'SQL' })).toBeVisible()
  const closed = page.getByRole('button', { name: 'Expand database schema panel' })
  if (await closed.isVisible()) await closed.click()
  await page.getByRole('button', { name: 'events', exact: true }).click()
  await page.getByRole('button', { name: /^properties/ }).click()
  await page.getByRole('button', { name: 'person', exact: true }).click()
  await checkPage('sql-tables')
  await page.getByRole('button', { name: /^\$browser/ }).first().click()
  await expect(page.getByRole('textbox', { name: 'SQL' })).toContainText('properties.$browser')
})

test('charts', async ({ page, checkPage }) => {
  const kinds: [sql: string, charts: [name: string, file: string][]][] = [
    [DEMO.daily, [['Line chart', 'line'], ['Stacked bar chart', 'stacked'], ['Pie chart', 'pie'], ['Big number', 'number'], ['Metric', 'metric'], ['Proportion bar', 'proportion']]],
    [DEMO.heat, [['2d heatmap', 'heat']]],
    [DEMO.points, [['Scatter plot', 'scatter']]],
    [DEMO.boxes, [['Box plot', 'boxes']]],
  ]
  for (const [sql, charts] of kinds) {
    await page.goto(at(sql))
    await page.getByRole('button', { name: 'Run', exact: true }).click()
    await expect(page.getByText(/^\d+ rows/)).toBeVisible()
    await page.getByRole('tab', { name: 'Visualization' }).click()
    for (const [name, file] of charts) {
      await page.getByRole('combobox', { name: 'Show as' }).click()
      await page.getByRole('option', { name, exact: true }).click()
      await expect(page.getByRole('listbox')).toHaveCount(0)
      await checkPage(`sql-${file}`)
    }
  }
  await page.getByRole('button', { name: /^Split view/ }).click()
  await checkPage('sql-split')
})

test('variables, filters and saving', async ({ page, world, checkPage }) => {
  await page.goto(at(DEMO.variable.replace(' LIMIT', ' AND {filters} LIMIT')))
  await page.getByRole('button', { name: /^Variables/ }).click()
  await page.getByRole('button', { name: /^Event name/ }).click()
  await page.getByLabel('Event name', { exact: true }).fill('order placed')
  await checkPage('sql-variables')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: /^Filters/ }).click()
  await page.getByRole('button', { name: 'Add filter' }).click()
  await page.getByRole('option', { name: /browser/i }).first().click()
  await page.keyboard.press('Escape')
  await checkPage('sql-filters')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Save as' }).click()
  await page.getByRole('menuitem', { name: 'Insight' }).click()
  await checkPage('sql-save')
  await page.getByLabel('Name', { exact: true }).fill('Orders')
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
  await expect(page).toHaveURL(/\/insights\//)
  expect(sqlData(world).insights.filter(({ name }) => name === 'Orders')).toHaveLength(1)
  await page.goto('/project/1/sql')
  await expect(page.getByRole('button', { name: 'Close Orders' })).toBeVisible()
})

test('the pages of the variables', async ({ page, checkPage }) => {
  await page.goto('/project/1/data-management/variables')
  await expect(page.getByRole('link', { name: 'Event name', exact: true })).toBeVisible()
  await checkPage('sql-variables-list')
  await page.getByRole('link', { name: 'Event name', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Event name' })).toBeVisible()
  await checkPage('sql-variable')
})
