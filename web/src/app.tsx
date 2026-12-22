import { QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { type RouterHistory, RouterProvider } from '@tanstack/react-router'

import { ApiError } from './api/request'
import { meQuery } from './features/auth/api'
import { createAppRouter } from './router'

export function createApp(history?: RouterHistory) {
  let leaving = false
  const queryClient: QueryClient = new QueryClient({
    queryCache: new QueryCache({
      // The session ended while the app was open. Pages still need their data until the
      // sign-in page has replaced them.
      onError: (error) => {
        const expired = error instanceof ApiError && error.status === 401
        if (!expired || leaving || !queryClient.getQueryData(meQuery.queryKey)) return
        leaving = true
        const next = router.latestLocation.href
        void router.navigate({ to: '/login', search: { next } }).finally(() => {
          leaving = false
          queryClient.clear()
        })
      },
    }),
    defaultOptions: {
      queries: {
        staleTime: 10_000,
        // Only what may work the next time.
        retry: (count, error) =>
          count < 2 && error instanceof ApiError && (error.status === 0 || error.status >= 502),
      },
    },
  })
  const router = createAppRouter(queryClient, history)
  return { queryClient, router }
}

export function App({ app }: { app: ReturnType<typeof createApp> }) {
  return (
    <QueryClientProvider client={app.queryClient}>
      <RouterProvider router={app.router} />
    </QueryClientProvider>
  )
}
