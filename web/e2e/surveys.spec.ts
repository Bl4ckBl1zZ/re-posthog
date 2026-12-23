import { expect, test } from './fixtures'

const ONE = '/project/1/surveys/0190aaaa-0000-7000-8000-000000000001'

test('surveys', async ({ page, checkPage }) => {
  await page.goto('/project/1/surveys')
  await expect(page.getByText('Checkout feedback')).toBeVisible()
  await checkPage('surveys')
  await page.goto(ONE)
  await expect(page.getByText('41.7')).toBeVisible()
  await checkPage('survey-results')
  await page.getByRole('tab', { name: 'Responses' }).click()
  await expect(page.getByText('Too slow')).toBeVisible()
  await checkPage('survey-responses')
  await page.getByRole('tab', { name: 'Setup' }).click()
  await checkPage('survey-setup')
  await page.goto(`${ONE}/edit`)
  await expect(page.getByRole('region', { name: 'Preview' })).toBeVisible()
  await checkPage('survey-editor')
})
