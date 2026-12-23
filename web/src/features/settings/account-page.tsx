import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe } from '@/app/session'
import { setTheme, useTheme } from '@/app/theme'
import { Button } from '@/components/button'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { PasswordInput } from '@/components/password-input'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { meQuery } from '@/features/auth/api'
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
              <TextField label="E-mail" type="email" value={me.email} readOnly autoComplete="email" />
              <div>
                <Button type="submit" variant="primary" loading={save.isPending}>
                  Save changes
                </Button>
              </div>
            </Form>
            <UnsavedGuard when={isDirty} />
          </div>
        </Panel>
        {me.has_password && <PasswordPanel />}
        <Panel title="Theme" description="Stored in this browser only.">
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
      </div>
    </>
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
