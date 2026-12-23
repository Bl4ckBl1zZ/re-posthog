import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { useEffect } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { useSignOut } from '@/app/account-menu'
import { useMe } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { ErrorState, Skeleton } from '@/components/states'

import { meQuery, verifyEmail } from './api'
import { ConfirmEmailNotice, useMustConfirmEmail } from './confirm-email'
import { AuthLayout, TEXT_LINK } from './layout'

/** Where the link in the mail leads. Only the person of the link can use it, so the route asks to sign in. */
export function VerifyEmailPage() {
  const { token } = getRouteApi('/signed-in/verify_email/$token').useParams()
  const me = useMe()
  const queryClient = useQueryClient()
  const mustConfirm = useMustConfirmEmail()
  const leave = useSignOut()
  const { mutate, error, isSuccess } = useMutation({
    mutationFn: verifyEmail,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: meQuery.queryKey }),
  })
  // The link works once. React runs effects twice while developing, which `useMutation` ignores.
  useEffect(() => mutate(token), [mutate, token])

  const goOn = (
    <LinkButton to="/" variant="primary">
      Continue
    </LinkButton>
  )
  if (isSuccess) {
    return (
      <AuthLayout title="Address confirmed" description={`${me.email} is yours. Thank you.`}>
        {goOn}
      </AuthLayout>
    )
  }
  if (!error) {
    return (
      <AuthLayout title="Confirming your address">
        <Skeleton className="h-8 w-full" />
      </AuthLayout>
    )
  }
  if (!(error instanceof ApiError) || error.code !== 'invalid_token') {
    return (
      <AuthLayout title="Confirm your address">
        <ErrorState title="This did not work" error={error} onRetry={() => mutate(token)} />
      </AuthLayout>
    )
  }
  if (me.is_email_verified) {
    return (
      <AuthLayout
        title="Already confirmed"
        description={`${me.email} is confirmed. If you wanted to change to another address, this link does not work any more: ask for a new one in the settings of your account.`}
      >
        {goOn}
      </AuthLayout>
    )
  }
  return (
    <AuthLayout
      title="This link does not work"
      description={`It has expired, was used before, or is for another account. You are signed in as ${me.email}.`}
      footer={
        <>
          <Link to="/" className={TEXT_LINK}>
            Continue without
          </Link>{' '}
          or{' '}
          <button type="button" className={TEXT_LINK} onClick={() => leave.mutate(`/verify_email/${token}`)}>
            use another account
          </button>
        </>
      }
    >
      {mustConfirm ? <ConfirmEmailNotice>Get a new link by e-mail.</ConfirmEmailNotice> : <Button onClick={() => mutate(token)}>Try again</Button>}
    </AuthLayout>
  )
}
