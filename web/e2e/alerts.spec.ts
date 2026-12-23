import { expect, test } from './fixtures'

const FIRST = '0195cccc-0000-7000-8000-000000000001'

test('alerts', async ({ page, checkPage }) => {
  await page.goto('/project/1/alerts')
  await expect(page.getByText('Sign-ups fell')).toBeVisible()
  await checkPage('alerts')
  await page.goto(`/project/1/alerts?alert=${FIRST}`)
  await expect(page.getByText(/is less than lower threshold/)).toBeVisible()
  await checkPage('alert-details')
  await page.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'Change alert' })).toBeVisible()
  await checkPage('alert-form')
})

test('subscriptions', async ({ page, checkPage }) => {
  await page.goto('/project/1/alerts?tab=subscriptions&subscription=5')
  await expect(page.getByText(/refused the message/)).toBeVisible()
  await checkPage('subscription-details')
  await page.getByRole('button', { name: 'Change', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'Change subscription' })).toBeVisible()
  await checkPage('subscription-form')
})

test('state of the instance', async ({ page, world, checkPage }) => {
  world.instanceAdmin = true
  await page.goto('/project/1/instance')
  await expect(page.getByText('210 GB free of 400 GB')).toBeVisible()
  await checkPage('instance')
})
