import { useQueryErrorResetBoundary } from '@tanstack/react-query'
import { type ErrorComponentProps, Outlet, useRouter } from '@tanstack/react-router'
import { createContext, lazy, type ReactNode, Suspense, useContext, useEffect } from 'react'

import { ApiError } from '@/api/request'
import { Banner } from '@/components/banner'
import { LinkButton } from '@/components/button'
import { ErrorBoundary, isOldBuild } from '@/components/error-boundary'
import { EmptyState, ErrorState } from '@/components/states'
import { Toaster } from '@/components/toast'
import { TooltipProvider } from '@/components/tooltip'

import { useSessionEnded } from './session-end'

const SignInAgain = lazy(() => import('./sign-in-again'))

export function RootLayout() {
  const ended = useSessionEnded()
  return (
    <TooltipProvider delay={400}>
      <Outlet />
      {ended && (
        <ErrorBoundary fallback={<SignInElsewhere />}>
          <Suspense>
            <SignInAgain />
          </Suspense>
        </ErrorBoundary>
      )}
      <Toaster />
    </TooltipProvider>
  )
}

/** When the dialog cannot be loaded, such as after an update. The page and its edits stay. */
function SignInElsewhere() {
  return (
    <div role="alert" className="fixed inset-x-4 top-4 z-50 mx-auto max-w-lg shadow-popup">
      <Banner tone="warning">
        Your session has ended.{' '}
        <a href="/login" target="_blank" rel="noreferrer" className="font-medium underline">
          Sign in in another tab
        </a>
        , then come back to this one.
      </Banner>
    </div>
  )
}

/** True inside of the navigation, which has the `<main>` of the page. */
export const InFrame = createContext(false)

function Main({ children }: { children: ReactNode }) {
  const Tag = useContext(InFrame) ? 'div' : 'main'
  return <Tag className="p-6">{children}</Tag>
}

export function NotFoundPage() {
  return (
    <Main>
      <NotFound />
    </Main>
  )
}

/** For a page inside the navigation, where something with this id does not exist. */
export function NotFound() {
  return (
    <>
      <title>Page not found · Analytics</title>
      <EmptyState isPage title="Page not found" action={<LinkButton to="/">Go to the start page</LinkButton>}>
        The address may be wrong, or you may not have access to it.
      </EmptyState>
    </>
  )
}

/** Any page that throws. */
export function ErrorPage({ error: thrown }: ErrorComponentProps) {
  const error = thrown instanceof Error ? thrown : new Error(String(thrown))
  const router = useRouter()
  const { reset } = useQueryErrorResetBoundary()
  useEffect(() => reset(), [reset])
  const stale = isOldBuild(error)
  const message = stale
    ? 'The app was updated in the meantime.'
    : 'Something went wrong in the app. Reloading may help.'
  return (
    <Main>
      <title>Error · Analytics</title>
      <ErrorState
        isPage
        title={stale ? 'This page needs a reload' : 'This page could not be shown'}
        error={error instanceof ApiError ? error : new Error(message)}
        onRetry={() => {
          if (error instanceof ApiError) void router.invalidate()
          else window.location.reload()
        }}
      />
    </Main>
  )
}
