import { expect, test } from './fixtures'

const url = '/project/1/experiments'

test('list and its tabs', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('link', { name: /Green button/ })).toBeVisible()
  await checkPage('experiments')
  for (const tab of ['Shared metrics', 'Holdout groups', 'History', 'Settings']) {
    await page.getByRole('tab', { name: tab }).click()
    await checkPage(`experiments-${tab.toLowerCase().replace(' ', '-')}`)
  }
})

test('an experiment and its parts', async ({ page, checkPage }) => {
  await page.goto(`${url}/1`)
  await expect(page.getByRole('table', { name: 'Primary metrics' }).getByText('+21%')).toBeVisible()
  await page.getByRole('button', { name: /^Exposures/ }).click()
  await expect(page.locator('canvas').first()).toBeVisible()
  await checkPage('experiment')
  for (const tab of ['Settings', 'Code', 'Recordings', 'History']) {
    await page.getByRole('tab', { name: tab }).click()
    await checkPage(`experiment-${tab.toLowerCase()}`)
  }
  await page.getByRole('button', { name: 'End experiment' }).click()
  await expect(page.getByRole('dialog', { name: 'End experiment' })).toBeVisible()
  await checkPage('experiment-end')
})

test('three steps to a new one', async ({ page, checkPage }) => {
  await page.goto(`${url}/new`)
  await page.getByRole('textbox', { name: 'Name' }).fill('Big text')
  await checkPage('experiment-new')
  await page.getByRole('button', { name: 'Continue' }).click()
  await expect(page.getByRole('region', { name: 'Traffic preview' })).toBeVisible()
  await checkPage('experiment-new-variants')
  await page.getByRole('button', { name: 'Continue' }).click()
  await expect(page.getByRole('heading', { name: 'How to measure impact?' })).toBeVisible()
  await checkPage('experiment-new-analytics')
})

test('a shared metric', async ({ page, checkPage }) => {
  await page.goto(`${url}/shared-metrics/5`)
  await expect(page.getByRole('heading', { name: /Revenue/ })).toBeVisible()
  await checkPage('shared-metric')
})
