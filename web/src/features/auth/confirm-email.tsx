import { useQuery } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'

import { meQuery, preflightQuery, requestEmailVerification } from './api'

/** True if this person still has to open the link in our mail. Never on a server without mail. */
export function useMustConfirmEmail(): boolean {
  const me = useMe()
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? false
  // Missing on a server from before there was such a thing.
  return canMail && me.is_email_verified === false
}

/** Asks for the link in our mail to be opened, and sends another one. */
export function ConfirmEmailNotice({ children }: { children?: string }) {
  const me = useMe()
  // The link opens in another tab. Back in this one, the notice goes away.
  useQuery({ ...meQuery, refetchOnWindowFocus: 'always' })
  const again = useMutation({ mutationFn: requestEmailVerification })
  return (
    <Banner tone={again.error ? 'danger' : 'warning'}>
      <span className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <span className="min-w-0 wrap-anywhere" role="status">
          {again.error
            ? again.error.message
            : again.isSuccess
              ? `A new link is on its way to ${me.email}. Look in the spam folder too.`
              : (children ?? `Confirm your e-mail address with the link that we sent to ${me.email}.`)}
        </span>
        {!again.isSuccess && (
          <Button size="sm" onClick={() => again.mutate()} loading={again.isPending}>
            Send again
          </Button>
        )}
      </span>
    </Banner>
  )
}
