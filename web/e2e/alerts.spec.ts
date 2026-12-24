import { expect, test } from './fixtures'

const FIRST = '0195cccc-0000-7000-8000-000000000001'

test('alerts', async ({ page, checkPage }) => {
  await page.goto('/project/1/alerts')
  await expect(page.getByRole('link', { name: 'Sign-ups fell' })).toBeVisible()
  await checkPage('alerts')
  await page.goto(`/project/1/alerts?alert=${FIRST}`)
  await expect(page.getByRole('dialog', { name: 'Edit alert' })).toBeVisible()
  await expect(page.getByText(/It would have fired in/)).toBeVisible()
  await checkPage('alert-form')
  await page.getByRole('radio', { name: /Anomaly detection/ }).click()
  await page.getByRole('button', { name: 'Simulate' }).click()
  await expect(page.getByText('1 anomaly')).toBeVisible()
  await checkPage('alert-simulation')
  await page.getByRole('tab', { name: 'Schedule' }).click()
  await page.getByRole('switch', { name: 'Quiet hours' }).click()
  await checkPage('alert-schedule')
  await page.getByRole('tab', { name: 'History' }).click()
  await expect(page.getByText(/is less than lower threshold/)).toBeVisible()
  await checkPage('alert-details')
})

test('a new alert goes through four steps', async ({ page, checkPage }) => {
  await page.goto('/project/1/alerts')
  await page.getByRole('button', { name: 'New alert' }).click()
  await page.getByLabel('Name', { exact: true }).fill('Few visits')
  await page.getByLabel('Insight', { exact: true }).click()
  await page.getByRole('option', { name: 'Visits per day' }).click()
  await page.getByLabel('Less than').fill('10')
  await checkPage('alert-new')
  for (let step = 0; step < 3; step++) await page.getByRole('button', { name: 'Continue' }).click()
  await expect(page.getByText('value below 10')).toBeVisible()
  await checkPage('alert-review')
  await page.getByRole('button', { name: 'Create alert' }).click()
  await expect(page.getByRole('link', { name: 'Few visits' })).toBeVisible()
})

test('subscriptions', async ({ page, checkPage }) => {
  await page.goto('/project/1/subscriptions')
  await expect(page.getByRole('link', { name: 'Monday numbers' })).toBeVisible()
  await checkPage('subscriptions')
  await page.getByRole('link', { name: 'Monday numbers' }).click()
  await expect(page.getByText(/refused the message/)).toBeVisible()
  await checkPage('subscription-details')
  await page.getByRole('button', { name: 'Edit subscription' }).click()
  await expect(page.getByRole('dialog', { name: 'Edit subscription' })).toBeVisible()
  await checkPage('subscription-form')
})

test('state of the instance', async ({ page, world, checkPage }) => {
  world.instanceAdmin = true
  await page.goto('/project/1/instance')
  await expect(page.getByText('210 GB free of 400 GB')).toBeVisible()
  await checkPage('instance')
})
