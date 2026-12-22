import { useMutation, useQuery } from '@tanstack/react-query'
import { useMemo, useState } from 'react'
import { encode } from 'uqr'

import { useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { ErrorState, Skeleton } from '@/components/states'

import { confirmTwoFactor, createBackupCodes, startTwoFactor } from './api'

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

/** Links an authenticator app, checks one code, then shows backup codes. */
export function TwoFactorSetup({ onDone }: { onDone: () => void }) {
  const me = useMe()
  const [codes, setCodes] = useState<string[] | null>(null)
  // Each call makes a new secret, so it must run once, and not again on focus.
  const setup = useQuery({
    queryKey: ['two-factor-setup'],
    queryFn: startTwoFactor,
    staleTime: Infinity,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })
  const confirm = useMutation({
    mutationFn: async ({ token }: { token: string }) => {
      await confirmTwoFactor(token.replaceAll(/\s/g, ''))
      // The second factor is on by now. If only the codes fail, they can be made later.
      return createBackupCodes().then(
        (answer) => answer.backup_codes,
        () => null,
      )
    },
    onSuccess: (next) => (next ? setCodes(next) : onDone()),
  })

  if (codes) return <BackupCodes codes={codes} onDone={onDone} />
  if (setup.error) return <ErrorState error={setup.error} onRetry={() => void setup.refetch()} />
  if (!setup.data) return <Skeleton className="h-72 w-full" />
  const { secret } = setup.data
  const issuer = encodeURIComponent('Analytics')
  const uri = `otpauth://totp/${issuer}:${encodeURIComponent(me.email)}?secret=${secret}&issuer=${issuer}`
  return (
    <div className="flex flex-col gap-4">
      <p>Scan this with an authenticator app, such as your password manager.</p>
      <QrCode text={uri} />
      <div>
        <p className="mb-1 text-muted">Or type this key into the app:</p>
        <CopyField value={secret} label="key" />
      </div>
      <Form<{ token: string }> onSubmit={confirm.mutate} error={confirm.error}>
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
