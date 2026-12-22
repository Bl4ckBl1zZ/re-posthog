import { useQueryErrorResetBoundary } from '@tanstack/react-query'
import { type ErrorComponentProps, Outlet, useRouter } from '@tanstack/react-router'
import { useEffect } from 'react'

import { ApiError } from '@/api/request'
import { LinkButton } from '@/components/button'
import { EmptyState, ErrorState } from '@/components/states'
import { Toaster } from '@/components/toast'
import { TooltipProvider } from '@/components/tooltip'

export function RootLayout() {
  return (
    <TooltipProvider delay={400}>
      <Outlet />
      <Toaster />
    </TooltipProvider>
  )
}

export function NotFoundPage() {
  return (
    <main className="p-6">
      <title>Page not found · Analytics</title>
      <EmptyState isPage title="Page not found" action={<LinkButton to="/">Go to the start page</LinkButton>}>
        The address may be wrong, or you may not have access to it.
      </EmptyState>
    </main>
  )
}

/** Any page that throws. A new release removes old files, so a missing chunk needs a reload. */
export function ErrorPage({ error: thrown }: ErrorComponentProps) {
  const error = thrown instanceof Error ? thrown : new Error(String(thrown))
  const router = useRouter()
  const { reset } = useQueryErrorResetBoundary()
  useEffect(() => reset(), [reset])
  const stale = /dynamically imported module|module script/i.test(error.message)
  const message = stale
    ? 'The app was updated in the meantime.'
    : 'Something went wrong in the app. Reloading may help.'
  return (
    <main className="p-6">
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
    </main>
  )
}
