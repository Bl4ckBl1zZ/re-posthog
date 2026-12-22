import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { type RouterHistory, RouterProvider } from '@tanstack/react-router'

import { ApiError, onSessionEnd } from './api/request'
import { askToSignIn } from './app/session-end'
import { meQuery } from './features/auth/api'
import { createAppRouter } from './router'

export function createApp(history?: RouterHistory) {
  const queryClient = new QueryClient({
    defaultOptions: {
      // `always`: say that the server cannot be reached, instead of waiting in silence and
      // sending later what the person has given up on.
      mutations: { networkMode: 'always' },
      queries: {
        networkMode: 'always',
        refetchOnReconnect: true,
        staleTime: 10_000,
        // Only what may work the next time.
        retry: (count, error) =>
          count < 2 && error instanceof ApiError && (error.status === 0 || error.status >= 502),
      },
    },
  })
  onSessionEnd(() => (queryClient.getQueryData(meQuery.queryKey) ? askToSignIn() : null))
  // The Back button can bring a whole page back as it was, also after signing out.
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) window.location.reload()
  })
  return { queryClient, router: createAppRouter(queryClient, history) }
}

export function App({ app }: { app: ReturnType<typeof createApp> }) {
  return (
    <QueryClientProvider client={app.queryClient}>
      <RouterProvider router={app.router} />
    </QueryClientProvider>
  )
}
