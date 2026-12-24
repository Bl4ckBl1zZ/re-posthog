import { globSync } from 'node:fs'
import { basename } from 'node:path'
import { fileURLToPath } from 'node:url'

import { expect, test } from './fixtures'

const examples = globSync('**/*.gallery.tsx', { cwd: fileURLToPath(new URL('../src', import.meta.url)) })
for (const name of examples.map((path) => basename(path, '.gallery.tsx'))) {
  test(`example ${name}`, async ({ page, checkPage }) => {
    await page.goto(`/gallery/${name}`)
    await expect(page.getByRole('heading', { level: 1, name })).toBeVisible()
    await page.waitForLoadState('networkidle')
    const width = page.viewportSize()?.width ?? 1440
    await page.setViewportSize({ width, height: width > 1000 ? 1400 : 2200 })
    await checkPage(`example-${name}`)
  })
}

test.describe('components', () => {
  test.beforeEach(({ page }) => page.goto('/gallery/'))

  test('all components', async ({ page, checkPage }) => {
    await expect(page.getByRole('textbox', { name: 'Query' })).toBeVisible()
    await expect(page.getByRole('row', { name: /^event 0 / })).toBeVisible()
    // The whole page in one picture.
    const width = page.viewportSize()?.width ?? 1440
    await page.setViewportSize({ width, height: width > 1000 ? 3600 : 4600 })
    await checkPage('components')
  })

  test('date range', async ({ page, checkPage }) => {
    await page.getByRole('button', { name: /Date range/ }).click()
    const dialog = page.getByRole('dialog', { name: 'Date range' })
    await expect(dialog).toBeVisible()
    await checkPage('date-range')
    await dialog.getByRole('button', { name: 'Custom fixed date range…' }).click()
    await checkPage('date-range-fixed')
    await dialog.getByLabel('From').fill('2026-12-01')
    await dialog.getByLabel('To', { exact: true }).fill('2026-12-15')
    await page.getByRole('button', { name: 'Apply' }).click()
    await expect(page.getByRole('button', { name: /Date range/ })).toHaveText('1 Dec 2026 – 15 Dec 2026')
  })

  test('property filter by keyboard only', async ({ page, checkPage }) => {
    await page.getByRole('button', { name: 'Add filter' }).press('Enter')
    await expect(page.getByRole('option', { name: 'Browser', exact: true })).toBeVisible()
    await checkPage('property-filter')
    await page.keyboard.type('plan')
    await expect(page.getByRole('option')).toHaveCount(1)
    await page.keyboard.press('Enter')
    const values = page.getByRole('combobox', { name: 'Values' }).last()
    await values.focus()
    await page.keyboard.type('bus')
    await expect(page.getByRole('option', { name: 'business' })).toBeVisible()
    await page.keyboard.press('Enter')
    const filters = JSON.parse((await page.getByTestId('filters').textContent()) ?? '[]') as unknown[]
    expect(filters.at(-1)).toEqual({ type: 'person', key: 'plan', operator: 'exact', value: ['business'] })
  })

  test('editor completes, runs, and lets the keyboard out', async ({ page }) => {
    const editor = page.getByRole('textbox', { name: 'Query' })
    await editor.click()
    await page.keyboard.press('ControlOrMeta+Enter')
    await expect(page.getByText('Ran 1 times')).toBeVisible()
    await page.keyboard.press('ControlOrMeta+A')
    await page.keyboard.type('SELECT dist')
    await page.keyboard.press('Tab')
    await expect(editor).not.toBeFocused()
  })

  test('virtual table keeps few rows and sorts all of them', async ({ page }) => {
    const table = page.getByRole('table', { name: 'Many rows' })
    await expect(table).toHaveAttribute('aria-rowcount', '5001')
    expect(await table.getByRole('row').count()).toBeLessThan(60)
    await table.getByRole('button', { name: 'Count' }).click()
    await table.getByRole('button', { name: 'Count' }).click()
    await expect(table.getByRole('row').nth(1)).toContainText('5002')
    await page.getByRole('region', { name: 'Many rows' }).evaluate((element) => element.scrollTo(0, element.scrollHeight))
    await expect(table.locator('tr[aria-rowindex="5001"]')).toBeVisible()
    await expect(table.locator('tr[aria-rowindex="5001"]')).toContainText('event 0')
  })

  test('dialogs, menu and toasts', async ({ page, checkPage }) => {
    await page.getByRole('button', { name: 'Dialog', exact: true }).click()
    await expect(page.getByRole('dialog', { name: 'New report' })).toBeVisible()
    await checkPage('dialog')
    await page.keyboard.press('Escape')
    await expect(page.getByRole('button', { name: 'Dialog', exact: true })).toBeFocused()

    await page.getByRole('button', { name: 'Confirm', exact: true }).click()
    const confirm = page.getByRole('button', { name: 'Delete report' })
    await expect(confirm).toBeDisabled()
    await page.getByLabel(/Type Sales/).fill('Sales')
    await confirm.click()
    await expect(page.getByRole('alertdialog')).toHaveCount(0)

    await page.getByRole('button', { name: 'Menu', exact: true }).click()
    await checkPage('menu')
    await page.getByRole('menuitem', { name: 'Delete' }).click()
    const news = page.getByRole('region', { name: 'Notifications' })
    await expect(news).toHaveAttribute('aria-live', 'polite')
    await expect(news.getByRole('heading', { name: 'Could not delete' })).toBeVisible()
    await checkPage('toast')
  })
})
