import { expect, test } from './fixtures'

const url = '/project/1/error_tracking'

test('from the list of issues to a stack trace', async ({ page, checkPage }) => {
  await page.goto(url)
  await expect(page.getByRole('link', { name: 'TypeError' })).toBeVisible()
  await checkPage('errors')
  await page.getByRole('link', { name: 'TypeError' }).click()
  await expect(page.getByRole('list', { name: 'Exceptions' })).toBeVisible()
  await checkPage('errors-issue-list')
})

test('one exception with its code, properties and what came before', async ({ page, checkPage }) => {
  const issue = `${url}/0195eeee-0000-7000-8000-000000000001?event=0195dddd-0000-7000-8000-000000000001&at=2026-12-22T12:30:00.000Z`
  await page.goto(issue)
  await expect(page.getByRole('region', { name: 'Code around line 42' })).toBeVisible()
  await checkPage('errors-issue')
  await page.getByRole('tab', { name: 'Properties' }).click()
  await checkPage('errors-issue-properties')
  await page.getByRole('tab', { name: 'Timeline' }).click()
  await expect(page.getByText('added to cart')).toBeVisible()
  await checkPage('errors-issue-timeline')
})

test('insights', async ({ page, checkPage }) => {
  await page.goto(`${url}/insights`)
  await expect(page.getByText('Sessions with a crash')).toBeVisible()
  await checkPage('errors-insights')
})

test('configuration', async ({ page, checkPage }) => {
  await page.goto(`${url}/configuration?section=suppression_rules`)
  await expect(page.getByText('Drop 90%')).toBeVisible()
  await checkPage('errors-rules')
  await page.getByRole('button', { name: /^Edit rule 1/ }).click()
  await expect(page.getByRole('button', { name: 'Test rule' })).toBeVisible()
  await checkPage('errors-rule')
  await page.goto(`${url}/configuration?section=symbol_sets`)
  await expect(page.getByText('This file has no source map.')).toBeVisible()
  await checkPage('errors-source-maps')
  await page.goto(`${url}/configuration?section=spikes`)
  await expect(page.getByRole('table', { name: 'Recent spikes' })).toBeVisible()
  await checkPage('errors-spikes')
})
