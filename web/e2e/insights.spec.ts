import { alerts } from '../src/features/alerts/mock'
import { expect, test } from './fixtures'

test('every kind of insight is drawn, to look at and to edit', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights')
  await expect(page.getByRole('link', { name: /Visits per day/ })).toBeVisible()
  await checkPage('insights')
  for (const [number, name] of [
    [1, 'Visits per day'],
    [2, 'From visit to order'],
    [3, 'Who comes back'],
    [4, 'Ways through the shop'],
    [5, 'Stickiness of Pageview'],
    [6, 'New and lost people'],
  ] as const) {
    await page.goto(`/project/1/insights/insight${number}`)
    await expect(page.getByRole('figure', { name })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Edit', exact: true })).toBeVisible()
    await checkPage(`insight-${number}`)
    await page.goto(`/project/1/insights/insight${number}/edit`)
    await expect(page.getByRole('figure', { name })).toBeVisible()
    await expect(page.getByRole('group', { name: 'Kind of insight' })).toBeVisible()
    await checkPage(`insight-${number}-edit`)
  }
})

test('the menu for a new insight, and the way to save one', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights')
  await page.getByRole('button', { name: 'New', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'New insight' })).toBeVisible()
  await checkPage('insights-new-menu')
  await page.getByRole('dialog', { name: 'New insight' }).getByRole('link', { name: /^World map/ }).click()
  await expect(page.getByRole('figure')).toBeVisible()
  await page.getByRole('heading', { level: 1 }).getByRole('button').click()
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Countries')
  await page.getByRole('textbox', { name: 'Name', exact: true }).press('Enter')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page).toHaveURL(/\/insights\/insight\d+$/)
  await expect(page.getByRole('heading', { name: 'Countries' })).toBeVisible()
})

test('several insights at once, and the tabs of the list', async ({ page, world, checkPage }) => {
  const { subscriptions } = alerts(world)
  subscriptions.push({ ...subscriptions[0]!, id: 77, title: 'Daily visits', resource_type: 'insight', dashboard: null, insight: 1, insight_short_id: 'insight1', resource_name: 'Visits per day' })
  await page.goto('/project/1/insights')
  const boxes = page.getByRole('checkbox', { name: 'Select this row' })
  await boxes.nth(0).click()
  await boxes.nth(1).click()
  await expect(page.getByText('2 items selected')).toBeVisible()
  await checkPage('insights-selected')
  await page.getByRole('tab', { name: 'Notifications' }).click()
  await expect(page.getByRole('table', { name: 'Notifications' })).toBeVisible()
  await checkPage('insights-notifications')
  await page.getByRole('tab', { name: 'Alerts' }).click()
  await expect(page.getByRole('table', { name: 'Alerts' })).toBeVisible()
  await checkPage('insights-alerts')
})

test('all charts of trends', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights/insight1/edit')
  for (const display of ['Stacked bar chart', 'Number', 'Bar chart (totals)', 'Donut chart', 'Table', 'World map', 'Calendar heatmap']) {
    await page.getByRole('combobox', { name: 'Chart type' }).click()
    await page.getByRole('option').filter({ has: page.getByText(display, { exact: true }) }).click()
    await expect(page.getByRole('combobox', { name: 'Chart type' })).toContainText(display)
    await expect(page.getByRole('figure', { name: 'Visits per day' })).toBeVisible()
    // The old drawing stays until the new results are there.
    await page.waitForTimeout(800)
    await expect(page.locator('main [aria-busy=true]')).toHaveCount(0)
    await checkPage(`trends-${display.toLowerCase().replace(/[^a-z]+/g, '-')}`)
  }
})

test('the looks of a chart, and the dates beside a calendar', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights/insight1/edit')
  await expect(page.getByRole('figure', { name: 'Visits per day' })).toBeVisible()
  await page.getByRole('button', { name: /^Options/ }).click()
  await page.getByRole('switch', { name: 'Show values on series' }).click()
  await checkPage('insight-options')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: /^Date range/ }).click()
  // The popup stands still by then, and must not make the page wider when its content changes.
  await page.waitForTimeout(500)
  await page.getByRole('button', { name: 'Custom fixed date range…' }).click()
  await checkPage('insight-dates')
})

test('a drag over the chart chooses its dates', async ({ page }) => {
  await page.goto('/project/1/insights/insight1')
  const plot = page.getByRole('figure', { name: 'Visits per day' }).getByRole('application')
  const box = (await plot.boundingBox())!
  await page.mouse.move(box.x + box.width * 0.4, box.y + 60)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width * 0.7, box.y + 60, { steps: 5 })
  await page.mouse.up()
  await expect(page.getByRole('button', { name: 'Reset' })).toBeVisible()
  await expect(page.getByRole('button', { name: /^Date range/ })).not.toHaveAccessibleName('Date range: Last 7 days')
})

test('the panel with the actions of an insight', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights/insight1')
  await page.getByRole('button', { name: 'Open the panel with actions and details' }).click()
  await expect(page.getByRole('button', { name: 'Delete insight' })).toBeVisible()
  await checkPage('insight-panel')
})

test('the persons behind a value', async ({ page, checkPage }) => {
  await page.goto('/project/1/insights/insight3')
  const table = page.getByRole('figure', { name: 'Who comes back' })
  await table.getByRole('button', { name: /%/ }).first().click()
  await expect(page.getByRole('dialog').getByText('ada@example.com')).toBeVisible()
  await expect(page.getByRole('table', { name: 'Who came back when' })).toBeVisible()
  await checkPage('insight-persons-grid')
  await page.goto('/project/1/insights/insight1')
  await page.getByRole('region', { name: 'Detailed results' }).getByRole('button', { name: /Show the people$/ }).last().click()
  await expect(page.getByRole('dialog').getByText('ada@example.com')).toBeVisible()
  await checkPage('insight-persons')
})
