import { expect, test } from './fixtures'

const STUBS = ['dashboard', 'insights', 'sql', 'annotations', 'persons', 'cohorts', 'replay', 'feature_flags']

for (const path of STUBS) {
  test(`page ${path}`, async ({ page, checkPage }) => {
    await page.goto(`/project/1/${path}`)
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    await checkPage(`page-${path}`)
  })
}
