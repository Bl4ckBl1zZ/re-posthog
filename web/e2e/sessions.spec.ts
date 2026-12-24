import { expect, test } from './fixtures'

test('from the list of sessions to one of them', async ({ page, checkPage }) => {
  await page.goto('/project/1/activity/explore')
  await page.getByRole('navigation', { name: 'Activity' }).getByRole('link', { name: 'Sessions' }).click()
  await expect(page.getByRole('heading', { level: 1, name: 'Explore sessions' })).toBeVisible()
  const link = page.getByRole('table', { name: 'Sessions' }).getByRole('link', { name: /^0195ffff/ }).first()
  await expect(link).toBeVisible()
  await checkPage('sessions')
  await link.click()
  const events = page.getByRole('region', { name: 'Events of the session' })
  await expect(events.getByRole('listitem')).toHaveCount(10)
  await checkPage('session')
  await events.getByRole('listitem').first().getByRole('button').first().click()
  await expect(events.getByRole('tab', { name: 'Raw' })).toBeVisible()
  await page.getByRole('link', { name: 'Sessions' }).last().click()
  await expect(page).toHaveURL(/activity\/sessions/)
})
