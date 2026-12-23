import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PasswordInput } from '@/components/password-input'

import { signIn, verifySecondFactor } from './api'

interface Step {
  step: 'password' | 'code'
  form: ReactNode
  description?: string
  /** Goes from the code back to the password. */
  restart: () => void
}

interface SignInProps {
  email?: string
  onDone: () => void | Promise<void>
  /** Puts the form on a page or into a dialog. */
  children: (step: Step) => ReactNode
}

const failed = (error: Error, code: string) => error instanceof ApiError && error.code === code

/** Password, then the second factor if there is one. */
export function SignIn({ email = '', onDone, children }: SignInProps) {
  const [step, setStep] = useState<Step['step']>('password')
  const [expired, setExpired] = useState(false)
  const login = useMutation({
    mutationFn: signIn,
    onSuccess: onDone,
    onError: (error) => failed(error, '2fa_required') && setStep('code'),
  })
  const restart = () => {
    setStep('password')
    login.reset()
    verify.reset()
  }
  const verify = useMutation({
    mutationFn: ({ token }: { token: string }) => verifySecondFactor(token.replaceAll(/\s/g, '')),
    onSuccess: onDone,
    onError: (error) => {
      if (!(error instanceof ApiError) || error.status !== 401) return
      setExpired(true)
      restart()
    },
  })
  if (step === 'code') {
    return children({
      step,
      restart,
      description: 'Open your authenticator app and type the 6 digits. A backup code works too.',
      form: (
        // A new key, or the box would keep the e-mail address that was in its place.
        <Form<{ token: string }> key="code" onSubmit={verify.mutate} error={verify.error}>
          <TextField label="Code" name="token" required mono autoFocus autoComplete="one-time-code" />
          <Button type="submit" variant="primary" loading={verify.isPending}>
            Sign in
          </Button>
        </Form>
      ),
    })
  }
  return children({
    step,
    restart,
    form: (
      <Form<{ email: string; password: string }> key="password" onSubmit={login.mutate} error={login.error}>
        {expired && !login.error && <Banner tone="warning">That took too long. Sign in again.</Banner>}
        <TextField
          label="E-mail"
          name="email"
          type="email"
          required
          defaultValue={email}
          autoFocus={email === ''}
          autoComplete="username"
        />
        <Field label="Password" name="password">
          <PasswordInput required autoFocus={email !== ''} autoComplete="current-password" />
        </Field>
        <Button type="submit" variant="primary" loading={login.isPending}>
          Sign in
        </Button>
      </Form>
    ),
  })
}
