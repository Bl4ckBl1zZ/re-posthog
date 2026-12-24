import { expect, test } from './fixtures'

const ONE = '/project/1/surveys/0190aaaa-0000-7000-8000-000000000001'
const DRAFT = '/project/1/surveys/0190aaaa-0000-7000-8000-000000000002'

test('list of surveys and its tabs', async ({ page, checkPage }) => {
  await page.goto('/project/1/surveys')
  await expect(page.getByText('Checkout feedback')).toBeVisible()
  await checkPage('surveys')
  await page.goto('/project/1/surveys?tab=settings')
  await expect(page.getByRole('region', { name: 'Preview' })).toBeVisible()
  await checkPage('surveys-settings')
})

test('results of a survey', async ({ page, checkPage }) => {
  await page.goto(ONE)
  await expect(page.getByText('41.7')).toBeVisible()
  await expect(page.getByText('Too slow')).toBeVisible()
  await checkPage('survey-results')
  await page.getByRole('button', { name: 'Filters' }).click()
  await expect(page.getByRole('region', { name: 'Filters of the survey' })).toBeVisible()
  await checkPage('survey-filters')
  await page.goto(`${ONE}?tab=responses`)
  await page.getByRole('button', { name: 'Show details' }).first().click()
  await expect(page.getByRole('button', { name: 'View recording' }).first()).toBeVisible()
  await checkPage('survey-responses')
})

test('review of a draft', async ({ page, checkPage }) => {
  await page.goto(DRAFT)
  await expect(page.getByRole('button', { name: 'Launch survey' })).toBeVisible()
  await checkPage('survey-draft')
})

test('both editors', async ({ page, checkPage }) => {
  await page.goto('/project/1/surveys/new')
  await expect(page.getByRole('button', { name: /^Net promoter score/ })).toBeVisible()
  await checkPage('survey-templates')
  for (const step of ['questions', 'where', 'when', 'look']) {
    await page.goto(`/project/1/surveys/new?template=csat&editor=guided&step=${step}`)
    await expect(page.getByRole('region', { name: 'Preview' })).toBeVisible()
    await checkPage(`survey-guide-${step}`)
  }
  await page.goto(`${ONE}/edit?editor=full`)
  await expect(page.getByRole('region', { name: 'Preview' })).toBeVisible()
  await checkPage('survey-editor')
})
