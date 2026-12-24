import { act, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, TEST_CODE, TEST_PASSWORD, type World } from '@/testing/world'

import { INVITE_TOKEN, INVITED, RESET_TOKEN, resetLink, VERIFY_TOKEN, verifyLink } from './mock'

const VERIFY = '/api/users/@me/verify_email/'
const COMPLETE = '/api/reset/complete/'
const KEY = { label: 'Old script', mask_value: 'phx_...aaaa', created_at: '2026-12-01T00:00:00Z', last_used_at: null }
const PASSWORD = 'another good one'
const unconfirmed = (world: World) => {
  world.emailVerified = false
}

test('the link in the mail confirms the address, once', async () => {
  const { world } = renderApp(`/verify_email/${VERIFY_TOKEN}`, unconfirmed)
  expect(await screen.findByRole('heading', { name: 'Address confirmed' })).toBeTruthy()
  expect(sent(world, 'POST', VERIFY)).toEqual([{ token: VERIFY_TOKEN }])
  expect(world.emailVerified).toBe(true)
})

test('someone who is not signed in signs in first and comes back to the link', async () => {
  const { user, world } = renderApp(`/verify_email/${VERIFY_TOKEN}`, (world) => {
    unconfirmed(world)
    world.signedIn = false
  })
  await user.type(await screen.findByLabelText('E-mail'), world.user.email)
  await user.type(screen.getByLabelText('Password'), TEST_PASSWORD)
  expect(sent(world, 'POST', VERIFY)).toEqual([])
  await user.click(screen.getByRole('button', { name: 'Sign in' }))
  expect(await screen.findByRole('heading', { name: 'Address confirmed' })).toBeTruthy()
})

test('a dead link says whose account this is and sends a new one', async () => {
  const { user, world } = renderApp('/verify_email/old', unconfirmed)
  expect(await screen.findByRole('heading', { name: 'This link does not work' })).toBeTruthy()
  expect(screen.getByText(/You are signed in as robin@example.com/)).toBeTruthy()
  await user.click(await screen.findByRole('button', { name: 'Send again' }))
  expect(await screen.findByText(/A new link is on its way/)).toBeTruthy()
  expect(sent(world, 'POST', '/api/users/@me/request_email_verification/')).toHaveLength(1)
})

test('a link that was used is no problem for a confirmed address', async () => {
  renderApp(`/verify_email/${VERIFY_TOKEN}`, (world) => void (verifyLink(world).usedUp = true))
  expect(await screen.findByRole('heading', { name: 'Already confirmed' })).toBeTruthy()
})

test('a link works before the second factor that an organisation asks for', async () => {
  renderApp(`/verify_email/${VERIFY_TOKEN}`, (world) => {
    unconfirmed(world)
    for (const organization of world.organizations) organization.enforce_2fa = true
  })
  expect(await screen.findByRole('heading', { name: 'Address confirmed' })).toBeTruthy()
})

test('every page asks to confirm the address until that is done, also in another tab', async () => {
  const { user, world } = renderApp('/project/1/dashboard', unconfirmed)
  await user.click(await screen.findByRole('button', { name: 'Send again' }))
  expect(await screen.findByText(/A new link is on its way to robin@example.com/)).toBeTruthy()
  world.emailVerified = true
  act(() => void document.dispatchEvent(new Event('visibilitychange', { bubbles: true })))
  await waitFor(() => expect(screen.queryByText(/A new link is on its way/)).toBeNull())
})

test('a server without mail asks nobody to confirm', async () => {
  const { user } = renderApp('/project/1/settings/security', (world) => {
    unconfirmed(world)
    world.preflight.email_service_available = false
  })
  await user.click(await screen.findByRole('button', { name: 'Set up second factor' }))
  expect(await screen.findByLabelText('Your password')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Send again' })).toBeNull()
})

test('the second factor waits for a confirmed address', async () => {
  const { user } = renderApp('/project/1/settings/security', unconfirmed)
  await user.click(await screen.findByRole('button', { name: 'Set up second factor' }))
  const dialog = await screen.findByRole('dialog')
  expect(await within(dialog).findByText(/Confirm your e-mail address first/)).toBeTruthy()
  expect(within(dialog).queryByLabelText('Your password')).toBeNull()
})

test('an invite waits for a confirmed address', async () => {
  const { user } = renderApp(`/signup/${INVITE_TOKEN}`, (world) => {
    unconfirmed(world)
    world.user.email = INVITED
  })
  await user.click(await screen.findByRole('button', { name: 'Join' }))
  expect(await screen.findByText(/Confirm first that sam@example.com is yours/)).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Send again' })).toBeTruthy()
})

/** Opens the reset page of someone who is signed out. */
async function openReset(prepare?: (world: World) => void) {
  const app = renderApp(`/reset/${RESET_TOKEN}`, (world) => {
    world.signedIn = false
    prepare?.(world)
  })
  await app.user.type(await screen.findByLabelText('New password'), PASSWORD)
  return { ...app, submit: () => app.user.click(screen.getByRole('button', { name: 'Change password' })) }
}

test('a confirmed account without keys is asked nothing but the password', async () => {
  const { submit, world } = await openReset()
  expect(screen.queryByRole('radio')).toBeNull()
  await submit()
  expect(await screen.findByRole('heading', { name: 'Password changed' })).toBeTruthy()
  expect(sent(world, 'POST', COMPLETE)).toEqual([{ token: RESET_TOKEN, password: PASSWORD, leave_organizations: [] }])
})

test('a confirmed account sees its keys', async () => {
  const { submit, user, world } = await openReset((world) => void resetLink(world).api_keys.push(KEY))
  expect(screen.getByText('Old script')).toBeTruthy()
  expect(screen.queryByText(/Nobody has confirmed/)).toBeNull()
  await user.click(screen.getByRole('radio', { name: /remove them/ }))
  await submit()
  expect(await screen.findByText('1 API key removed.')).toBeTruthy()
  expect(sent(world, 'POST', COMPLETE).at(-1)).toMatchObject({ remove_api_keys: true })
})

test('a dead reset link says so before anything is typed', async () => {
  renderApp('/reset/old', (world) => void (world.signedIn = false))
  expect(await screen.findByRole('heading', { name: 'This link does not work' })).toBeTruthy()
})

test('an unconfirmed account shows keys and organisations, and no answer is chosen before', async () => {
  const { submit, user, world } = await openReset((world) => {
    unconfirmed(world)
    resetLink(world).api_keys.push(KEY)
  })
  expect(within(screen.getByRole('region', { name: 'API keys' })).getByText('Old script')).toBeTruthy()
  const [first, second] = world.organizations
  for (const radio of screen.getAllByRole('radio')) expect(radio.getAttribute('aria-checked')).toBe('false')
  await submit()
  // Nothing is sent as long as a question is open.
  expect(sent(world, 'POST', COMPLETE)).toEqual([])
  await user.click(screen.getByRole('radio', { name: /remove them/ }))
  const answer = async (name: string | undefined, choice: RegExp) =>
    user.click(within(screen.getByRole('radiogroup', { name: `Do you belong to ${name}?` })).getByRole('radio', { name: choice }))
  await answer(first?.name, /stay/)
  await answer(second?.name, /leave/)
  await submit()
  expect(await screen.findByText('1 API key removed.')).toBeTruthy()
  expect(screen.getByText('You left 1 organisation.')).toBeTruthy()
  expect(sent(world, 'POST', COMPLETE)).toEqual([
    { token: RESET_TOKEN, password: PASSWORD, remove_api_keys: true, leave_organizations: [second?.id] },
  ])
})

test('keys that appear after the page was opened are shown and asked about', async () => {
  const { submit, user, world } = await openReset((world) => {
    unconfirmed(world)
    resetLink(world).organizations = []
  })
  resetLink(world).api_keys.push(KEY)
  await submit()
  const keep = await screen.findByRole('radio', { name: /keep them/ })
  expect(screen.getByText(/The account has changed/)).toBeTruthy()
  await submit()
  // Nothing before the question has an answer.
  expect(sent(world, 'POST', COMPLETE)).toEqual([])
  await user.click(keep)
  await submit()
  expect(await screen.findByRole('heading', { name: 'Password changed' })).toBeTruthy()
  expect(sent(world, 'POST', COMPLETE).at(-1)).toMatchObject({ remove_api_keys: false, password: PASSWORD })
  expect(screen.queryByText(/removed/)).toBeNull()
})

test('a wrong code is a mistake in the code, not a dead link', async () => {
  const { submit, user, world } = await openReset((world) => {
    unconfirmed(world)
    world.totp = true
    resetLink(world).organizations = []
  })
  const code = screen.getByLabelText('Code')
  await user.type(code, '000 000')
  await submit()
  expect(await screen.findByText('This code is not valid, or was used already.')).toBeTruthy()
  expect(code.getAttribute('aria-invalid')).toBe('true')
  await user.clear(code)
  await user.type(code, TEST_CODE)
  await submit()
  expect(await screen.findByRole('heading', { name: 'Password changed' })).toBeTruthy()
  expect(sent(world, 'POST', COMPLETE).map(({ code }) => code)).toEqual(['000000', TEST_CODE])
})

test('a code that is asked for only at the end can still be given', async () => {
  const { submit, user, world } = await openReset()
  world.intercept = ({ path }) =>
    path === COMPLETE ? fail(400, '2fa_required', 'Enter a code of your authenticator app or a backup code.', 'code') : undefined
  await submit()
  const code = await screen.findByLabelText('Code')
  world.intercept = null
  await user.type(code, TEST_CODE)
  await submit()
  await waitFor(() => expect(sent(world, 'POST', COMPLETE).at(-1)).toMatchObject({ code: TEST_CODE }))
})

test('an administrator decides about the second factor and the keys one by one', async () => {
  const { user, world } = renderApp('/project/1/settings/members')
  const path = `/api/organizations/${world.organizationId}/members/u2/password_reset/`
  const open = async () => {
    await user.click(await screen.findByRole('button', { name: 'Actions for Kim Sample' }))
    await user.click(await screen.findByRole('menuitem', { name: 'Make a link for a new password' }))
    return within(await screen.findByRole('dialog'))
  }
  let dialog = await open()
  for (const box of dialog.getAllByRole('checkbox')) expect(box.getAttribute('aria-checked')).toBe('false')
  await user.click(dialog.getByRole('checkbox', { name: /second factor/ }))
  await user.click(dialog.getByRole('button', { name: 'Make link' }))
  await waitFor(() => expect(sent(world, 'POST', path)).toEqual([{ remove_second_factor: true, remove_api_keys: false }]))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  // The choice for one person is not kept for the next time.
  dialog = await open()
  expect(dialog.getByRole('checkbox', { name: /second factor/ }).getAttribute('aria-checked')).toBe('false')
})

test('the person sees what an administrator has chosen', async () => {
  const { submit } = await openReset((world) => {
    world.totp = true
    Object.assign(resetLink(world), { removes_second_factor: true, removes_api_keys: true, api_keys: [KEY] })
  })
  expect(screen.getByText(/also removes your second factor and your API keys/)).toBeTruthy()
  await submit()
  expect(await screen.findByText('1 API key removed.')).toBeTruthy()
  expect(screen.getByText(/The second factor is off/)).toBeTruthy()
})

test('administrators of only the project cannot delete it', async () => {
  const { router } = renderApp('/project/1/settings/project', (world) => {
    const [organization] = world.organizations
    if (organization) organization.membership_level = 1
  })
  expect((await screen.findByLabelText('Name')).hasAttribute('disabled')).toBe(false)
  await router.navigate({ to: '/project/$teamId/settings/danger-zone', params: { teamId: 1 } })
  expect((await screen.findByRole('button', { name: 'Delete project' })).getAttribute('aria-disabled')).toBe('true')
})

test('a reset in a browser where somebody else is signed in offers to sign out', async () => {
  const { user } = renderApp(`/reset/${RESET_TOKEN}`)
  await user.type(await screen.findByLabelText('New password'), PASSWORD)
  await user.click(screen.getByRole('button', { name: 'Change password' }))
  expect(await screen.findByText(/In this browser robin@example.com is signed in/)).toBeTruthy()
  expect(screen.queryByRole('link', { name: 'Go to sign in' })).toBeNull()
})
