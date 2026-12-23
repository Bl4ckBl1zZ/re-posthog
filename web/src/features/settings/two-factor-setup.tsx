import { useMemo } from 'react'
import { encode } from 'uqr'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PasswordInput } from '@/components/password-input'
import { ConfirmEmailNotice, useMustConfirmEmail } from '@/features/auth/confirm-email'

import { confirmTwoFactor, startTwoFactor } from './api'

/** Key of everything that changes the second factor, to know when a dialog may close. */
export const TWO_FACTOR = ['two-factor']

function QrCode({ text }: { text: string }) {
  const { size, path } = useMemo(() => {
    const code = encode(text, { border: 2 })
    const cells = code.data.flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : '')))
    return { size: code.size, path: cells.join('') }
  }, [text])
  return (
    // Always dark on white: some phone cameras cannot read it the other way round.
    <svg
      role="img"
      aria-label="QR code for your authenticator app"
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
      className="size-44 rounded-md border border-line bg-white"
    >
      <path d={path} fill="#000" />
    </svg>
  )
}

/** Asks for the password before something that protects the account changes. */
export function ConfirmPassword({
  label,
  onConfirm,
  pending,
  error,
}: {
  /** The action as a verb. */
  label: string
  onConfirm: (body: { current_password: string }) => void
  pending: boolean
  error: Error | null
}) {
  return (
    <Form<{ current_password: string }> onSubmit={onConfirm} error={error}>
      <Field label="Your password" name="current_password">
        <PasswordInput required autoComplete="current-password" />
      </Field>
      <div>
        <Button type="submit" variant="primary" loading={pending}>
          {label}
        </Button>
      </div>
    </Form>
  )
}

/** Links an authenticator app, checks one code, then shows backup codes. */
export function TwoFactorSetup({ onDone }: { onDone: () => void }) {
  const mustConfirm = useMustConfirmEmail()
  const start = useMutation({ mutationFn: startTwoFactor, gcTime: 0 })
  const confirm = useMutation({
    mutationKey: TWO_FACTOR,
    mutationFn: ({ token }: { token: string }) => confirmTwoFactor(token.replaceAll(/\s/g, '')),
    gcTime: 0,
  })

  const refused = start.error instanceof ApiError && start.error.code === 'email_not_verified'
  if (mustConfirm || refused) {
    return (
      <ConfirmEmailNotice>
        Confirm your e-mail address first, with the link that we sent you. Then come back to this page.
      </ConfirmEmailNotice>
    )
  }
  if (confirm.data) return <BackupCodes codes={confirm.data.backup_codes} onDone={onDone} />
  if (!start.data) {
    return <ConfirmPassword label="Continue" onConfirm={start.mutate} pending={start.isPending} error={start.error} />
  }
  const { secret, otpauth_url } = start.data
  return (
    <div className="flex flex-col gap-4">
      <p>Scan this with an authenticator app, such as your password manager.</p>
      <QrCode text={otpauth_url} />
      <div>
        <p className="mb-1 text-muted">Or type this key into the app:</p>
        <CopyField value={secret} label="key" />
      </div>
      <Form<{ token: string }> key="code" onSubmit={confirm.mutate} error={confirm.error}>
        <TextField
          label="Code from the app"
          name="token"
          required
          mono
          inputMode="numeric"
          autoComplete="one-time-code"
        />
        <div>
          <Button type="submit" variant="primary" loading={confirm.isPending}>
            Turn on
          </Button>
        </div>
      </Form>
    </div>
  )
}

export function BackupCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  return (
    <div className="flex flex-col gap-4">
      <Banner tone="warning">
        Store these codes in a safe place. Each works once, if you lose your phone. You cannot see them again.
      </Banner>
      <CodeBlock code={codes.join('\n')} label="Backup codes" />
      <div>
        <Button variant="primary" onClick={onDone}>
          I have stored them
        </Button>
      </div>
    </div>
  )
}
