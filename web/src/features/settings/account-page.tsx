import { useQuery, useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe } from '@/app/session'
import { setTheme, type Theme, useTheme } from '@/app/theme'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PasswordInput } from '@/components/password-input'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { cancelEmailChange, changeEmail, deleteAccount, displayName, meQuery, preflightQuery, requestReset } from '@/features/auth/api'
import { NewPasswordField } from '@/features/auth/new-password'
import { useEdits } from '@/lib/use-edits'

import { sessionsQuery, updateMe } from './api'
import { lettersOf, PicturePicker } from './picture'
import { Sessions } from './sessions'
import { Setting, SettingsPage } from './setting'
import { TwoFactor } from './two-factor'

export function AccountPage() {
  const me = useMe()
  return (
    <SettingsPage title="Profile">
      <Setting id="profile-picture" description="Shown next to your name to everybody in your organisations.">
        <PicturePicker of={{ kind: 'user' }} noun="picture" hasPicture={Boolean(me.picture)} shown={<Face />} />
      </Setting>
      <Setting id="details">
        <Details />
      </Setting>
      <Setting id="change-password" {...(!me.has_password && { title: 'Set password' })}>
        <Password />
      </Setting>
      <Setting id="2fa" description="Asks for a code from your phone when you sign in, so a stolen password is not enough.">
        <TwoFactor />
      </Setting>
      <Setting id="login-sessions" description="Devices that are signed in to your account. Sign out those that you do not know, and then change your password.">
        <Sessions />
      </Setting>
    </SettingsPage>
  )
}

export function CustomizationPage() {
  return (
    <SettingsPage title="Customization">
      <Setting id="theme" description="For this browser, and for others in which you have not chosen one.">
        <Select<Theme>
          aria-label="Theme"
          inline
          options={[
            { value: 'light', label: 'Light mode' },
            { value: 'dark', label: 'Dark mode' },
            { value: 'system', label: 'Sync with system' },
          ]}
          value={useTheme()}
          onChange={setTheme}
        />
      </Setting>
    </SettingsPage>
  )
}

export function DeleteAccountPage() {
  return (
    <SettingsPage title="Delete account">
      <Setting
        id="user-delete"
        description="Deletes your account, its sessions and its API keys. What you made for your organisations stays there without your name."
      >
        <DeleteAccount />
      </Setting>
    </SettingsPage>
  )
}

function Face() {
  const me = useMe()
  if (me.picture) return <img src={`/api/users/${me.uuid}/picture/?v=${me.picture}`} alt="" className="size-16 rounded-full object-cover" />
  return (
    <span aria-hidden className="inline-flex size-16 items-center justify-center rounded-full bg-accent-soft text-xl font-semibold text-accent select-none">
      {lettersOf(displayName(me))}
    </span>
  )
}

/** Accounts that came from elsewhere can have none. */
const NEEDS_PASSWORD = 'Set a password first'

function Details() {
  const me = useMe()
  const queryClient = useQueryClient()
  const { values, edit, isDirty } = useEdits({ name: me.name })
  const [isChanging, setChanging] = useState(false)
  const save = useMutation({
    mutationFn: updateMe,
    onSuccess: (next) => {
      queryClient.setQueryData(meQuery.queryKey, next)
      toast.success('Your name was saved')
    },
  })
  const cancel = useMutation({
    mutationFn: cancelEmailChange,
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      toast.success('Your address stays as it is')
    },
    onError: (error) => void toast.error('The change could not be cancelled', error.message),
  })
  return (
    <div className="flex max-w-md flex-col gap-4">
      <Form<{ name: string }> onSubmit={save.mutate} error={save.error}>
        <TextField label="Name" name="name" required value={values.name} onValueChange={(name) => edit({ name })} autoComplete="name" />
        <div>
          <Button type="submit" variant="primary" loading={save.isPending} disabledReason={isDirty ? undefined : 'Nothing has changed'}>
            Save changes
          </Button>
        </div>
      </Form>
      <UnsavedGuard when={isDirty} />
      <div className="flex flex-col items-start gap-2">
        <p className="font-medium">E-mail address</p>
        <p className="wrap-anywhere">{me.email}</p>
        {me.pending_email && (
          <Banner>
            <p>
              We sent a link to {me.pending_email}. The address changes when you open it, within a day. Until then the old one stays.
            </p>
            <button type="button" className="mt-1 font-medium underline underline-offset-2" onClick={() => cancel.mutate()}>
              Cancel change
            </button>
          </Banner>
        )}
        <Button onClick={() => setChanging(true)} disabledReason={me.has_password ? undefined : NEEDS_PASSWORD}>
          Change e-mail address
        </Button>
      </div>
      {isChanging && <EmailDialog onClose={() => setChanging(false)} />}
    </div>
  )
}

function EmailDialog({ onClose }: { onClose: () => void }) {
  const queryClient = useQueryClient()
  const change = useMutation({
    mutationFn: changeEmail,
    onSuccess: async ({ is_pending }) => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      void queryClient.invalidateQueries({ queryKey: sessionsQuery.queryKey })
      onClose()
      if (is_pending) toast.success('Open the link that we sent to the new address')
      else toast.success('E-mail address changed')
    },
  })
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title="Change e-mail address"
      description="You sign in with it. All your other sessions are signed out. Your API keys go on working."
    >
      <Form<{ email: string; current_password: string }> onSubmit={change.mutate} error={change.error}>
        <TextField label="New e-mail address" name="email" type="email" required autoFocus autoComplete="off" />
        <Field label="Your password" name="current_password">
          <PasswordInput required autoComplete="current-password" />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={change.isPending}>
            Change address
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

/** Sends a link to choose a new password without the old one. */
function useResetMail() {
  const me = useMe()
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? false
  const send = useMutation({
    mutationFn: () => requestReset(me.email),
    onError: (error) => void toast.error('The link could not be sent', error.message),
  })
  return { canMail, send, email: me.email }
}

function ResetSent({ children }: { children: ReactNode }) {
  return <Banner>We sent a link to {children}. Open it to choose a password. You are then signed out on every device.</Banner>
}

function Password() {
  const me = useMe()
  const queryClient = useQueryClient()
  const { canMail, send, email } = useResetMail()
  // A new key empties the boxes after saving.
  const [attempt, setAttempt] = useState(0)
  const change = useMutation({
    mutationFn: updateMe,
    onSuccess: () => {
      setAttempt((count) => count + 1)
      void queryClient.invalidateQueries({ queryKey: sessionsQuery.queryKey })
      toast.success('Password changed')
    },
  })
  const sent = send.isSuccess && <ResetSent>{email}</ResetSent>
  if (!me.has_password) {
    return (
      <div className="flex max-w-md flex-col items-start gap-3">
        <p className="text-muted">
          Your account has no password yet. {canMail ? 'We send you a link to choose one.' : 'Ask an administrator of your organisation for a link to choose one.'}
        </p>
        {sent}
        {canMail && (
          <Button onClick={() => send.mutate()} loading={send.isPending}>
            {send.isSuccess ? 'Send again' : 'Send link'}
          </Button>
        )}
      </div>
    )
  }
  return (
    <div className="max-w-md">
      <Form<{ current_password: string; password: string }> key={attempt} onSubmit={change.mutate} error={change.error}>
        {/* Password managers find the right entry by it. */}
        <input type="email" autoComplete="username" value={me.email} readOnly tabIndex={-1} aria-hidden className="sr-only" />
        <div className="flex flex-col gap-1">
          <Field label="Current password" name="current_password">
            <PasswordInput required autoComplete="current-password" />
          </Field>
          {canMail && (
            <button
              type="button"
              disabled={send.isPending}
              onClick={() => send.mutate()}
              className="self-end text-xs font-medium text-accent hover:underline disabled:opacity-50"
            >
              {send.isSuccess ? 'Send link again' : 'Forgot password?'}
            </button>
          )}
        </div>
        {sent}
        <NewPasswordField label="New password" />
        <div>
          <Button type="submit" variant="primary" loading={change.isPending}>
            Change password
          </Button>
        </div>
      </Form>
    </div>
  )
}

function DeleteAccount() {
  const me = useMe()
  const [open, setOpen] = useState(false)
  const remove = useMutation({
    mutationFn: deleteAccount,
    // Nothing of this person stays in memory.
    onSuccess: () => window.location.assign('/login'),
  })
  return (
    <>
      <Button
        variant="danger"
        disabledReason={me.has_password ? undefined : NEEDS_PASSWORD}
        onClick={() => {
          remove.reset()
          setOpen(true)
        }}
      >
        Delete account
      </Button>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title="Delete your account?"
        description="You leave all organisations at once, and scripts with your API keys stop working. This cannot be undone."
      >
        <Form<{ current_password: string }> onSubmit={remove.mutate} error={remove.error}>
          <Field label="Your password" name="current_password">
            <PasswordInput required autoComplete="current-password" />
          </Field>
          <DialogActions>
            <Button onClick={() => setOpen(false)}>Cancel</Button>
            <Button type="submit" variant="danger" loading={remove.isPending}>
              Delete my account
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </>
  )
}
