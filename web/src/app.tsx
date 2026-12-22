import { QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { type RouterHistory, RouterProvider } from '@tanstack/react-router'

import { ApiError } from './api/request'
import { meQuery } from './features/auth/api'
import { createAppRouter } from './router'

export function createApp(history?: RouterHistory) {
  const queryClient: QueryClient = new QueryClient({
    queryCache: new QueryCache({
      // The session ended while the app was open: the sign-in route takes over.
      onError: (error, query) => {
        const expired = error instanceof ApiError && error.status === 401
        if (!expired || query.queryKey[0] === 'me' || !queryClient.getQueryData(meQuery.queryKey)) return
        queryClient.removeQueries({ queryKey: meQuery.queryKey })
        void router.invalidate()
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
