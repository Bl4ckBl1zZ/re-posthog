import { useQueryClient } from '@tanstack/react-query'

import { Dialog } from '@/components/dialog'
import { meQuery } from '@/features/auth/api'
import { TEXT_LINK } from '@/features/auth/layout'
import { SignIn } from '@/features/auth/sign-in'

import { useSignOut } from './account-menu'
import { sessionIsBack } from './session-end'

/** Over the page that is open, which stays as it is with everything that was typed. */
export default function SignInAgain() {
  const queryClient = useQueryClient()
  const before = queryClient.getQueryData(meQuery.queryKey)
  const leave = useSignOut()
  const onDone = async () => {
    const me = await queryClient.fetchQuery({ ...meQuery, queryKey: ['me', 'again'], staleTime: 0, gcTime: 0 })
    // Requests that still wait must not be sent in the name of someone else.
    if (me.uuid !== before?.uuid) return window.location.assign('/')
    queryClient.setQueryData(meQuery.queryKey, me)
    sessionIsBack()
  }
  return (
    <SignIn email={before?.email ?? ''} onDone={onDone}>
      {({ step, form, description }) => (
        <Dialog
          open
          closable={false}
          onOpenChange={() => undefined}
          title={step === 'code' ? 'Enter your code' : 'Sign in again'}
          size="sm"
          description={step === 'code' ? description : 'Your session has ended. This page stays as you left it.'}
        >
          {form}
          <p className="mt-4 text-center">
            <button type="button" className={TEXT_LINK} onClick={() => leave.mutate(undefined)}>
              Leave this page
            </button>
          </p>
        </Dialog>
      )}
    </SignIn>
  )
}
