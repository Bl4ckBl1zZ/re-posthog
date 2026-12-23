import { expect, test } from './fixtures'

test('numbers, traces and messages', async ({ page, checkPage }) => {
  await page.goto('/project/1/ai')
  await expect(page.getByText('$18.42')).toBeVisible()
  await checkPage('ai-overview')
  await page.getByRole('tab', { name: 'Traces' }).click()
  await expect(page.getByRole('link', { name: /Answer a question/ })).toBeVisible()
  await checkPage('ai-traces')
  await page.getByRole('link', { name: /Answer a question/ }).click()
  await expect(page.getByText('Where is my order?')).toBeVisible()
  await checkPage('ai-trace')
})

test('prompts and assistants', async ({ page, checkPage }) => {
  await page.goto('/project/1/ai/prompts/support-agent')
  await expect(page.getByRole('heading', { name: 'Version 2' })).toBeVisible()
  await checkPage('ai-prompt')
  await page.goto('/project/1/ai/mcp')
  await expect(page.getByRole('heading', { name: 'Connect an assistant' })).toBeVisible()
  await checkPage('ai-mcp')
})
