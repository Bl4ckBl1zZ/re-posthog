import type { Page } from '@playwright/test'

import { BACKUP_CODE, INVITE_TOKEN, INVITED, RESET_TOKEN } from '@/features/auth/mock'
import { TEST_CODE, TEST_PASSWORD } from '@/testing/world'

import { expect, test } from './fixtures'

const heading = (page: Page, name: string) => page.getByRole('heading', { level: 1, name })

async function signIn(page: Page, password = TEST_PASSWORD, email = 'robin@example.com') {
  await page.getByLabel('E-mail').fill(email)
  await page.getByLabel('Password', { exact: true }).fill(password)
  await page.getByRole('button', { name: 'Sign in' }).click()
}

test('first set-up', async ({ page, world, checkPage }) => {
  Object.assign(world, { signedIn: false, organizations: [], organizationId: null, teamId: null })
  world.preflight.initiated = false
  await page.goto('/')
  await expect(page).toHaveURL(/\/setup$/)
  await checkPage('setup')
  await page.getByLabel('Your name').fill('Robin')
  await page.getByLabel('E-mail').fill('robin@example.com')
  await page.getByLabel('Password', { exact: true }).fill('password')
  await page.getByLabel('Organisation').fill('Northwind')
  await page.getByLabel('First project').fill('Web shop')
  await page.getByRole('button', { name: 'Create account' }).click()
  await expect(page.getByText('This password is too easy to guess.')).toBeVisible()
  await checkPage('setup-error')
  await page.getByLabel('Password', { exact: true }).fill(TEST_PASSWORD)
  await page.getByRole('button', { name: 'Create account' }).click()

  await expect(heading(page, 'Which products would you like to use?')).toBeVisible()
  await checkPage('onboarding-products')
  await page.getByRole('button', { name: /^Web analytics/ }).click()
  await page.getByRole('button', { name: 'Get started' }).click()
  await expect(heading(page, 'Install')).toBeVisible()
  await expect(page.getByText('Waiting for the first event')).toBeVisible()
  await checkPage('onboarding-install')
  await expect(page.getByText(/phc_project/).first()).toBeVisible()
})

test('another project', async ({ page, checkPage }) => {
  await page.goto('/project/1/dashboard')
  await page.getByRole('button', { name: /Change project/ }).click()
  await page.getByRole('menuitem', { name: 'Web shop' }).click()
  await page.getByRole('menuitem', { name: 'New project' }).click()
  await expect(page.getByRole('dialog', { name: 'Create a project within Northwind' })).toBeVisible()
  await checkPage('new-project')
  await page.getByLabel('Name').fill('Docs')
  await page.getByRole('button', { name: 'Create project' }).click()
  await expect(heading(page, 'Which products would you like to use?')).toBeVisible()
  await expect(page.getByRole('button', { name: /Change project/ })).toContainText('Docs')
})

test('sign in goes back to the page that was asked for', async ({ page, world, checkPage }) => {
  world.signedIn = false
  await page.goto('/project/2/persons')
  await expect(heading(page, 'Sign in')).toBeVisible()
  await checkPage('login')
  await signIn(page, 'wrong password')
  await expect(page.getByRole('alert')).toHaveText('Invalid e-mail or password.')
  await checkPage('login-error')
  await page.getByRole('button', { name: 'Show password' }).click()
  await expect(page.getByLabel('Password', { exact: true })).toHaveAttribute('type', 'text')
  await signIn(page)
  await expect(page).toHaveURL(/\/project\/2\/persons$/)
  await expect(heading(page, 'Persons')).toBeVisible()
})

test('never leaves the site after signing in', async ({ page, world, baseURL }) => {
  world.signedIn = false
  await page.goto('/login?next=//evil.example/x')
  await signIn(page)
  await expect(heading(page, 'Home')).toBeVisible()
  expect(new URL(page.url()).origin).toBe(baseURL)
})

for (const [name, code] of [['app', '123 456'], ['backup', BACKUP_CODE]] as const) {
  test(`second factor with a code from the ${name}`, async ({ page, world, checkPage }) => {
    Object.assign(world, { signedIn: false, totp: true })
    await page.goto('/login')
    await signIn(page)
    await expect(heading(page, 'Enter your code')).toBeVisible()
    await expect(page.getByLabel('Code')).toBeFocused()
    if (name === 'app') await checkPage('second-factor')
    await page.getByLabel('Code').fill('000000')
    await page.getByRole('button', { name: 'Sign in' }).click()
    await expect(page.getByText('This code is not valid.')).toBeVisible()
    await page.getByLabel('Code').fill(code)
    await page.getByRole('button', { name: 'Sign in' }).click()
    await expect(heading(page, 'Home')).toBeVisible()
  })
}

test('second factor that the organisation asks for', async ({ page, world, checkPage }) => {
  const [organization] = world.organizations
  if (organization) organization.enforce_2fa = true
  await page.goto('/project/1/persons')
  await expect(heading(page, 'Protect your account')).toBeVisible()
  await page.getByLabel('Your password').fill(TEST_PASSWORD)
  await page.getByRole('button', { name: 'Continue' }).click()
  await expect(page.getByRole('img', { name: /QR code/ })).toBeVisible()
  await checkPage('two-factor-required')
  await page.getByLabel('Code from the app').fill(TEST_CODE)
  await page.getByRole('button', { name: 'Turn on' }).click()
  await expect(page.getByText('test-code-10')).toBeVisible()
  await checkPage('backup-codes')
  await page.getByRole('button', { name: 'I have stored them' }).click()
  await expect(heading(page, 'Home')).toBeVisible()
})

test('ask for a reset link and use it', async ({ page, world, checkPage }) => {
  world.signedIn = false
  await page.goto('/login')
  await page.getByRole('link', { name: 'Forgot your password?' }).click()
  await expect(heading(page, 'Reset your password')).toBeVisible()
  await checkPage('reset-request')
  await page.getByLabel('E-mail').fill('robin@example.com')
  await page.getByRole('button', { name: 'Send link' }).click()
  await expect(heading(page, 'Check your e-mail')).toBeVisible()
  await checkPage('reset-sent')

  await page.goto(`/reset/${RESET_TOKEN}`)
  await page.getByLabel('New password').fill('another good one')
  await checkPage('reset')
  await page.getByRole('button', { name: 'Change password' }).click()
  await expect(heading(page, 'Password changed')).toBeVisible()
  await page.getByRole('link', { name: 'Go to sign in' }).click()
  await signIn(page, 'another good one')
  await expect(heading(page, 'Home')).toBeVisible()
})

test('old links say what to do', async ({ page, world, checkPage }) => {
  world.signedIn = false
  await page.goto('/reset/old')
  await expect(heading(page, 'This link does not work')).toBeVisible()
  await checkPage('reset-expired')
  await page.goto('/signup/old')
  await expect(heading(page, 'This invite does not work')).toBeVisible()
  await checkPage('invite-expired')
  world.preflight.email_service_available = false
  await page.goto('/reset')
  await expect(page.getByText('This server cannot send e-mail.')).toBeVisible()
  await checkPage('reset-no-email')
})

test('accept an invite with a new account', async ({ page, world, checkPage }) => {
  world.signedIn = false
  await page.goto(`/signup/${INVITE_TOKEN}`)
  await expect(heading(page, 'Join Northwind')).toBeVisible()
  await expect(page.getByLabel('E-mail')).toHaveValue('sam@example.com')
  await checkPage('invite')
  await page.getByLabel('Your name').fill('Sam')
  await page.getByLabel('Password', { exact: true }).fill(TEST_PASSWORD)
  await page.getByRole('button', { name: 'Create account and join' }).click()
  await expect(heading(page, 'Home')).toBeVisible()
})

test('an invited person with an account signs in first', async ({ page, world, checkPage }) => {
  Object.assign(world, { signedIn: false, invitedHasAccount: true })
  world.user.email = INVITED
  await page.goto(`/signup/${INVITE_TOKEN}`)
  await expect(page.getByText('sam@example.com has an account here.')).toBeVisible()
  await checkPage('invite-has-account')
  await page.getByRole('link', { name: 'Sign in' }).click()
  await signIn(page, TEST_PASSWORD, INVITED)
  await expect(page.getByRole('button', { name: 'Join' })).toBeVisible()
})

test('an invite for someone else', async ({ page, checkPage }) => {
  await page.goto(`/signup/${INVITE_TOKEN}`)
  await expect(page.getByText(/This invite is for sam@example.com/)).toBeVisible()
  await checkPage('invite-other')
  await page.getByRole('button', { name: 'Sign out to use the invite' }).click()
  await expect(heading(page, 'Sign in')).toBeVisible()
  // The way back is kept, but not in the address, as the server would log the secret in it.
  await expect(page).toHaveURL(/\/login$/)
  await signIn(page)
  await expect(page).toHaveURL(new RegExp(`/signup/${INVITE_TOKEN}$`))
})

test('a second factor that comes too late', async ({ page, world, checkPage }) => {
  Object.assign(world, { signedIn: false, totp: true })
  await page.goto('/login')
  await signIn(page)
  await expect(heading(page, 'Enter your code')).toBeVisible()
  world.waitingForCode = false
  await page.getByLabel('Code').fill(TEST_CODE)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByText('That took too long. Sign in again.')).toBeVisible()
  await checkPage('second-factor-expired')
})

test('accept an invite with an account that is signed in', async ({ page, world, checkPage }) => {
  world.user.email = INVITED
  await page.goto(`/signup/${INVITE_TOKEN}`)
  await expect(page.getByText('You are signed in as Robin Example (sam@example.com).')).toBeVisible()
  await checkPage('invite-signed-in')
  await page.getByRole('button', { name: 'Join' }).click()
  await expect(heading(page, 'Home')).toBeVisible()
})

test('someone without a project', async ({ page, world, checkPage }) => {
  const [organization] = world.organizations
  if (organization) Object.assign(organization, { membership_level: 1, teams: [], projects: [] })
  world.teamId = null
  await page.goto('/')
  await expect(heading(page, 'No project yet')).toBeVisible()
  await checkPage('no-project')
})
