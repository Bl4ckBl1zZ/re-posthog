import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe } from '@/app/session'
import { setTheme, useTheme } from '@/app/theme'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { PasswordInput } from '@/components/password-input'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { changeEmail, deleteAccount, meQuery } from '@/features/auth/api'
import { NewPasswordField } from '@/features/auth/new-password'
import { useEdits } from '@/lib/use-edits'

import { sessionsQuery, updateMe } from './api'

export function AccountPage() {
  const me = useMe()
  const theme = useTheme()
  const queryClient = useQueryClient()
  const { values, edit, isDirty } = useEdits({ name: me.name })
  const save = useMutation({
    mutationFn: updateMe,
    onSuccess: (next) => {
      queryClient.setQueryData(meQuery.queryKey, next)
      toast.success('Your name was saved')
    },
  })
  return (
    <>
      <PageHeader title="Your account" />
      <div className="flex flex-col gap-5">
        <Panel title="Profile">
          <div className="max-w-lg">
            <Form<{ name: string }> onSubmit={save.mutate} error={save.error}>
              <TextField
                label="Name"
                name="name"
                required
                value={values.name}
                onValueChange={(name) => edit({ name })}
                autoComplete="name"
              />
              <div>
                <Button type="submit" variant="primary" loading={save.isPending}>
                  Save changes
                </Button>
              </div>
            </Form>
            <UnsavedGuard when={isDirty} />
          </div>
        </Panel>
        <EmailPanel />
        {me.has_password && <PasswordPanel />}
        <Panel title="Theme" description="For this browser, and for others in which you have not chosen one.">
          <Select
            aria-label="Theme"
            inline
            options={[
              { value: 'system', label: 'Same as system' },
              { value: 'light', label: 'Light' },
              { value: 'dark', label: 'Dark' },
            ]}
            value={theme}
            onChange={setTheme}
          />
        </Panel>
        <DeletePanel />
      </div>
    </>
  )
}

/** Accounts that came from elsewhere can have none. */
const NEEDS_PASSWORD = 'Set a password first: sign out and choose “Forgot password?”.'

function EmailPanel() {
  const me = useMe()
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)
  const change = useMutation({
    mutationFn: changeEmail,
    onSuccess: async ({ is_pending }) => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      void queryClient.invalidateQueries({ queryKey: sessionsQuery.queryKey })
      setOpen(false)
      if (is_pending) toast.success('Open the link that we sent to the new address')
      else toast.success('E-mail address changed')
    },
  })
  return (
    <Panel title="E-mail address" description="You sign in with it.">
      <div className="flex max-w-lg flex-col gap-3">
        <p className="font-medium wrap-anywhere">{me.email}</p>
        {me.pending_email && (
          <Banner>
            We sent a link to {me.pending_email}. The address changes when you open it, within a day. Until then the old one
            stays.
          </Banner>
        )}
        <div>
          <Button
            disabled={!me.has_password}
            onClick={() => {
              change.reset()
              setOpen(true)
            }}
          >
            Change e-mail address
          </Button>
        </div>
        {!me.has_password && <p className="text-muted">{NEEDS_PASSWORD}</p>}
      </div>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title="Change e-mail address"
        description="All your other sessions are signed out. Your API keys go on working."
      >
        <Form<{ email: string; current_password: string }> onSubmit={change.mutate} error={change.error}>
          <TextField label="New e-mail address" name="email" type="email" required autoFocus autoComplete="off" />
          <Field label="Your password" name="current_password">
            <PasswordInput required autoComplete="current-password" />
          </Field>
          <DialogActions>
            <Button onClick={() => setOpen(false)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={change.isPending}>
              Change address
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </Panel>
  )
}

function DeletePanel() {
  const me = useMe()
  const [open, setOpen] = useState(false)
  const remove = useMutation({
    mutationFn: deleteAccount,
    // Nothing of this person stays in memory.
    onSuccess: () => window.location.assign('/login'),
  })
  return (
    <Panel title="Delete account">
      <p className="mb-3 max-w-xl text-muted">
        Deletes your account, its sessions and its API keys. What you made for your organisations stays there without your
        name.
      </p>
      <Button
        variant="danger"
        disabled={!me.has_password}
        onClick={() => {
          remove.reset()
          setOpen(true)
        }}
      >
        Delete account
      </Button>
      {!me.has_password && <p className="mt-2 text-muted">{NEEDS_PASSWORD}</p>}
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
    </Panel>
  )
}

function PasswordPanel() {
  const queryClient = useQueryClient()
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
  return (
    <Panel title="Password">
      <div className="max-w-sm">
        <Form<{ current_password: string; password: string }>
          key={attempt}
          onSubmit={change.mutate}
          error={change.error}
        >
          <Field label="Current password" name="current_password">
            <PasswordInput required autoComplete="current-password" />
          </Field>
          <NewPasswordField label="New password" />
          <div>
            <Button type="submit" loading={change.isPending}>
              Change password
            </Button>
          </div>
        </Form>
      </div>
    </Panel>
  )
}
