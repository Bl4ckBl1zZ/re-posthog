import { INVITE_TOKEN, INVITED, RESET_TOKEN, resetLink, VERIFY_TOKEN } from '@/features/auth/mock'
import { sent, TEST_CODE, TEST_PASSWORD } from '@/testing/world'

import { expect, test } from './fixtures'

const DAY = 86_400_000
const ago = (days: number) => new Date(Date.now() - days * DAY).toISOString()
const KEYS = [
  { label: 'Nightly export', mask_value: 'phx_...x7Qa', created_at: ago(40), last_used_at: ago(1) },
  { label: 'A key with a very long name that somebody chose', mask_value: 'phx_...b2Lk', created_at: ago(2), last_used_at: null },
]

test('confirm an address after signing up', async ({ page, world, checkPage }) => {
  world.signedIn = false
  world.preflight.initiated = false
  await page.goto('/')
  await page.getByLabel('Your name').fill('Robin Example')
  await page.getByLabel('E-mail').fill('robin@example.com')
  await page.getByLabel('Password', { exact: true }).fill(TEST_PASSWORD)
  await page.getByLabel('Organisation').fill('Northwind')
  await page.getByLabel('First project').fill('Web shop')
  await page.getByRole('button', { name: 'Create account' }).click()
  await expect(page.getByText('Confirm your e-mail address with the link that we sent to robin@example.com.')).toBeVisible()
  await checkPage('confirm-notice')
  await page.getByRole('button', { name: 'Send again' }).click()
  await expect(page.getByText(/A new link is on its way/)).toBeVisible()
  await checkPage('confirm-sent-again')
  await page.goto(`/verify_email/${VERIFY_TOKEN}`)
  await expect(page.getByRole('heading', { name: 'Address confirmed' })).toBeVisible()
  await checkPage('confirm-done')
  await page.getByRole('link', { name: 'Continue' }).click()
  await expect(page.getByRole('main')).toBeVisible()
  await expect(page.getByText(/Confirm your e-mail address/)).toHaveCount(0)
})

test('the link in the mail asks to sign in first', async ({ page, world, checkPage }) => {
  world.signedIn = false
  world.emailVerified = false
  await page.goto(`/verify_email/${VERIFY_TOKEN}`)
  await page.getByLabel('E-mail').fill('robin@example.com')
  await page.getByLabel('Password', { exact: true }).fill(TEST_PASSWORD)
  await checkPage('confirm-sign-in')
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('heading', { name: 'Address confirmed' })).toBeVisible()
})

test('a dead link to confirm', async ({ page, world, checkPage }) => {
  world.emailVerified = false
  await page.goto('/verify_email/old')
  await expect(page.getByRole('heading', { name: 'This link does not work' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Send again' })).toBeVisible()
  await checkPage('confirm-dead-link')
})

test('second factor and invites wait for the address', async ({ page, world, checkPage }) => {
  world.emailVerified = false
  await page.goto('/project/1/settings/security')
  await page.getByRole('button', { name: 'Set up second factor' }).click()
  await expect(page.getByRole('dialog').getByText(/Confirm your e-mail address first/)).toBeVisible()
  await checkPage('confirm-before-2fa')
  world.user.email = INVITED
  await page.goto(`/signup/${INVITE_TOKEN}`)
  await page.getByRole('button', { name: 'Join' }).click()
  await expect(page.getByText(/Confirm first that/)).toBeVisible()
  await checkPage('confirm-before-joining')
})

test('reset an account that nobody confirmed', async ({ page, world, checkPage }) => {
  world.signedIn = false
  world.emailVerified = false
  world.totp = true
  resetLink(world).api_keys.push(...KEYS)
  await page.goto(`/reset/${RESET_TOKEN}`)
  await page.getByLabel('New password').fill('another good one')
  await expect(page.getByRole('radio', { checked: true })).toHaveCount(0)
  await checkPage('reset-choices')
  const width = page.viewportSize()?.width ?? 1440
  await page.setViewportSize({ width, height: 1500 })
  await checkPage('reset-choices-whole')
  await page.getByLabel('Code').fill('000000')
  // Every question needs an answer: the browser stops at the first one without.
  await page.getByRole('button', { name: 'Change password' }).click()
  expect(sent(world, 'POST', '/api/reset/complete/')).toEqual([])
  await page.getByRole('radio', { name: /remove them/ }).click()
  for (const group of await page.getByRole('radiogroup', { name: /Do you belong to/ }).all()) {
    await group.getByRole('radio', { name: /stay/ }).click()
  }
  await page.getByRole('button', { name: 'Change password' }).click()
  await expect(page.getByText('This code is not valid, or was used already.')).toBeVisible()
  await checkPage('reset-wrong-code')
  await page.getByLabel('Code').fill(TEST_CODE)
  await page.getByRole('button', { name: 'Change password' }).click()
  await expect(page.getByText('2 API keys removed.')).toBeVisible()
  await checkPage('reset-done-removed')
})

test('an administrator resets a member', async ({ page, world, checkPage }) => {
  world.preflight.email_service_available = false
  world.totp = true
  await page.goto('/project/1/settings/members')
  await page.getByRole('button', { name: 'New password for Kim Sample' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('checkbox', { checked: true })).toHaveCount(0)
  await checkPage('member-reset')
  await dialog.getByRole('checkbox', { name: /second factor/ }).click()
  await dialog.getByRole('button', { name: 'Make link' }).click()
  await expect(dialog.getByText(/Pass this link on/)).toBeVisible()
  await checkPage('member-reset-link')
  world.signedIn = false
  await page.goto(`/reset/${RESET_TOKEN}`)
  await expect(page.getByText(/also removes your second factor/)).toBeVisible()
  await checkPage('reset-by-admin')
})

test('limits of keys are explained', async ({ page, checkPage }) => {
  await page.goto('/project/1/settings/api-keys')
  await page.getByRole('button', { name: 'New key' }).click()
  await page.getByRole('combobox', { name: 'Access', exact: true }).click()
  await page.getByRole('option', { name: /Limited/ }).click()
  await page.getByText('Not invites, and no new members in a project').scrollIntoViewIfNeeded()
  await checkPage('key-scopes')
})
