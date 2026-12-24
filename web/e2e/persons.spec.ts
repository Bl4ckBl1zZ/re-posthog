import { expect, test } from './fixtures'

test('the card of a person leads to the person', async ({ page, checkPage }) => {
  await page.goto('/project/1/persons')
  // A link that opens a card first.
  const name = page.getByRole('button', { name: 'ada@example.com', exact: true })
  await expect(name).toBeVisible()
  await checkPage('persons')
  await name.click()
  await expect(page.getByRole('dialog', { name: 'About ada@example.com' })).toBeVisible()
  await checkPage('person-card')
  await name.click()
  await expect(page.getByRole('heading', { level: 1, name: 'ada@example.com' })).toBeVisible()
  await checkPage('person')
})

test('a property is changed in its place', async ({ page }) => {
  await page.goto('/project/1/persons')
  await page.getByRole('button', { name: 'ada@example.com', exact: true }).click()
  await page.getByRole('link', { name: 'ada@example.com' }).first().click()
  await page.getByRole('button', { name: 'Change plan' }).click()
  const box = page.getByRole('textbox', { name: 'New value of plan' })
  await box.fill('business')
  await box.press('Enter')
  await expect(page.getByRole('button', { name: 'Change plan' })).toContainText('business')
})

test('the tabs of a person', async ({ page, checkPage }) => {
  await page.goto('/project/1/person/user-1')
  await expect(page.getByRole('heading', { level: 1, name: 'ada@example.com' })).toBeVisible()
  for (const [tab, picture] of [
    ['Events', 'person-events'],
    ['Feature flags', 'person-flags'],
    ['Cohorts', 'person-cohorts'],
  ] as const) {
    await page.getByRole('tab', { name: tab, exact: true }).click()
    await checkPage(picture)
  }
  await page.getByRole('button', { name: 'Split IDs' }).click()
  await expect(page.getByRole('dialog', { name: 'Split IDs' })).toBeVisible()
  await checkPage('person-split')
})

test('groups', async ({ page, checkPage }) => {
  await page.goto('/project/1/groups')
  await expect(page.getByRole('heading', { level: 1, name: 'Companies' })).toBeVisible()
  await checkPage('groups')
  await page.getByRole('link', { name: 'Acme' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Acme' })).toBeVisible()
  await checkPage('group')
  await page.getByRole('button', { name: 'View all' }).last().click()
  await expect(page.getByRole('tab', { name: 'Related people & groups' })).toHaveAttribute('aria-selected', 'true')
})
