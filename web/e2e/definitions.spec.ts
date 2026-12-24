import { expect, test } from './fixtures'

test('events', async ({ page, checkPage }) => {
  await page.goto('/project/1/data-management/events')
  await expect(page.getByRole('link', { name: 'order placed', exact: true })).toBeVisible()
  await checkPage('event-definitions')
  await page.getByRole('button', { name: 'Create event' }).click()
  await expect(page.getByRole('dialog', { name: 'Create event' })).toBeVisible()
  await checkPage('event-definition-new')
  await page.keyboard.press('Escape')
  await page.getByRole('link', { name: 'order placed', exact: true }).click()
  await expect(page.getByRole('table', { name: 'Properties of order placed' })).toBeVisible()
  await checkPage('event-definition')
  await page.getByRole('button', { name: 'Delete' }).click()
  await page.getByRole('radio', { name: 'Delete and stop ingesting' }).click()
  await expect(page.getByRole('button', { name: 'Delete and drop events' })).toBeVisible()
  await checkPage('event-definition-delete')
})

test('properties', async ({ page, checkPage }) => {
  await page.goto('/project/1/data-management/properties')
  await expect(page.getByRole('link', { name: 'amount' })).toBeVisible()
  await checkPage('property-definitions')
  await page.getByRole('link', { name: 'amount' }).click()
  await expect(page.getByText('Verification status')).toBeVisible()
  await checkPage('property-definition')
})
